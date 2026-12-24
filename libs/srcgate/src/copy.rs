//! The words of a catalog read as copy: short labels, short buttons, no filler.
//!
//! The rules for every text an app shows, in English and in German:
//!
//! 1. A line under a title or a button that says it again goes. One that keeps a person from a
//!    mistake stays and holds one fact ("Times are in UTC.").
//! 2. A button is a verb and its thing ("Create Account"): at most 24 characters in English and
//!    36 in German, one action per button. It has no article and no "it" or "them", and neither
//!    has a title, a tab or a menu entry ("Add DNS records", not "Add the lines").
//! 3. A label (a title, a button, a tab, a placeholder, a tip, a state of at most three words)
//!    has no full stop. A sentence keeps its stop.
//! 4. No filler: "new" before what a button creates, "Your", "simply", "easily", "Please",
//!    "Welcome to", "Don't worry".
//! 5. A text says what the thing does: not what it does not do, and not what comes later.
//! 6. An error says what happened and the next step. A confirmation of something that cannot be
//!    taken back says so and nothing else. A name that somebody else gave stays as they wrote it.
//! 7. A sentence has at most about 20 words and one fact. No "may" or "usually" where the app
//!    knows, no caveat in small print.
//! 8. German is formal ("Sie", and only where a dialog asks the person something). A button, a
//!    menu entry and a tab are an infinitive or a noun; a message is impersonal; a status line ends
//!    in an ellipsis ("Öffne …").
//! 9. The last part of a key says what the text is: `-title`, `-label`, `-button` and the others
//!    of [`LABEL_STOP`] are labels; `-note`, `-lead`, `-hint` and the others of [`explainers`] are
//!    lines under a title. A new line under a title gets a key of the second kind, so it is counted.
//!    `-info` is what stands behind the (?) beside a title (`azul_appkit::help`): it is in nobody's
//!    way and is not counted. What is needed to go on, and what happens to data, never goes there.
//! 10. What is rarely changed stands in one section "Advanced", closed until it is opened. Site
//!     hosting has three nouns: Runner (Runner), Website (Website), Database (Datenbank).
//!
//! 11. A thing has the name that other products use: DNS record, server, website, certificate,
//!     token, folder. Not "line", "name", "way" or "place", and not what it is called in the code.
//!
//! 12. A text says the thing itself, or it is not there. A sentence that fits every program ("1 item
//!     needs attention", "Something went wrong", "Alles in Ordnung", "Eine Sache braucht einen
//!     Blick") says nothing of this one: "No recovery code", "The mail server is stopped", and the
//!     button that settles it. A row of a sidebar holds a name, never a sentence or a state.
//!
//! Rules 1 to 4, 9 and 12 are checked by words; the others are for the person who writes the text.
//! What the words cannot check is why rule 12 was missed for a year: every one of those texts was
//! short, polite, without an article and without a full stop. The form was right, and it said nothing.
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
//!   code hands to a button ([`button_keys`]);
//! - [`VAGUE`]: a phrase that would fit every program ([`vague_phrase`]), and a button that names
//!   nothing it does ("Look", "Let's start", "Ansehen").
//!
//! [`explainers`] counts the keys that name a line under a title or a button (`-note`, `-lead`,
//! `-intro`, `-subtitle`, `-hint`, `-help`, ...), and [`with_article`] names the buttons, titles
//! and other labels that say an article: a gate holds both counts per catalog, so a new one is
//! seen.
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

/// A text that would fit every program.
pub const VAGUE: &str = "vague";

/// Every rule [`check`] knows, by name.
pub static RULES: &[&str] = &[PHRASE, LABEL_STOP, SHORT_STOP, BUTTON_LENGTH, VAGUE];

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

/// The English phrases that fit every program and say nothing of this one, in lower case. Each was in a catalog, or is what a writer
/// puts there next.
static EN_VAGUE: &[&str] = &[
    "needs attention",
    "need attention",
    "needs your attention",
    "need your attention",
    "requires attention",
    "needs a look",
    "need a look",
    "things to look at",
    "something to look at",
    "worth a look",
    "take a look",
    "have a look",
    "action required",
    "action needed",
    "action item",
    "action items",
    "something went wrong",
    "something is wrong",
    "went wrong",
    "an error occurred",
    "an error has occurred",
    "unexpected error",
    "needs you now",
    "keep an eye on",
    "something to watch",
    "as it should be",
    "as they should be",
    "may or may not",
    "is everything ok",
    "everything is fine",
    "everything is ok",
    "everything is okay",
    "everything is in order",
    "everything looks good",
    "everything works",
    "looks good",
    "all good",
    "all set",
    "all is well",
    "good to go",
    "ready to go",
    "let's start",
    "let's go",
    "let's get started",
    "get started",
    "oops",
    "uh-oh",
    "sit back",
    "hang tight",
    "just a moment",
    "almost there",
    "congratulations",
    "good news",
    "seamless",
    "seamlessly",
    "effortless",
    "effortlessly",
    "hassle-free",
    "take control",
    "peace of mind",
    "at your fingertips",
    "with ease",
    "sorry",
    "unfortunately",
];

/// The German phrases that fit every program, in lower case.
static DE_VAGUE: &[&str] = &[
    "braucht einen blick",
    "brauchen einen blick",
    "einen blick wert",
    "eine sache",
    "zum ansehen",
    "braucht aufmerksamkeit",
    "brauchen aufmerksamkeit",
    "ihre aufmerksamkeit",
    "erfordert aufmerksamkeit",
    "handlungsbedarf",
    "aktion erforderlich",
    "maßnahme erforderlich",
    "handeln erforderlich",
    "etwas ist schiefgelaufen",
    "schiefgelaufen",
    "schiefgegangen",
    "ein fehler ist aufgetreten",
    "ist ein fehler aufgetreten",
    "unerwarteter fehler",
    "braucht sie jetzt",
    "im blick",
    "wie es sein soll",
    "wie sie sein sollen",
    "alles in ordnung",
    "alles gut",
    "alles bereit",
    "alles klar",
    "alles bestens",
    "sieht gut aus",
    "los geht's",
    "los geht’s",
    "legen sie los",
    "loslegen",
    "einen moment geduld",
    "fast geschafft",
    "geschafft",
    "glückwunsch",
    "herzlichen glückwunsch",
    "gute nachrichten",
    "nahtlos",
    "mühelos",
    "kinderleicht",
    "im handumdrehen",
    "volle kontrolle",
    "auf knopfdruck",
    "leider",
];

/// The English words that are a button and name nothing it does, in lower case.
static EN_NAMELESS: &[&str] = &["look", "go", "go on", "proceed", "do it", "got it", "understood", "yes", "sure"];

/// The German words that are a button and name nothing it does, in lower case.
static DE_NAMELESS: &[&str] = &["ansehen", "los", "verstanden", "ja", "klar"];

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
    "sub",
    "about",
    "why",
];

/// The words no button and no title says, in lower case: the articles, and what stands for a thing instead of its name.
static EN_ARTICLES: &[&str] = &["the", "a", "an", "it", "them"];

/// The German articles, in lower case. "des" is none here: it only joins two nouns ("Adresse des
/// Servers"), as "der" and "einer" do between two of them ("Adresse der Seite").
static DE_ARTICLES: &[&str] = &[
    "der", "die", "das", "den", "dem", "ein", "eine", "einen", "einem", "einer",
];

/// The German words after which an article belongs to the phrase ("Aus der Liste entfernen").
static DE_BEFORE_ARTICLE: &[&str] = &[
    "ab", "an", "auf", "aus", "bei", "durch", "für", "gegen", "gegenüber", "hinter", "in", "mit",
    "nach", "neben", "ohne", "seit", "statt", "trotz", "über", "um", "unter", "von", "vor",
    "während", "wegen", "zu", "zwischen",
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

/// The first phrase of `lang` in `value` that would fit every program.
#[must_use]
pub fn vague_phrase(value: &str, lang: Lang) -> Option<&'static str> {
    let low = value.to_lowercase();
    let list = match lang {
        Lang::En => EN_VAGUE,
        Lang::De => DE_VAGUE,
    };
    list.iter().copied().find(|p| says(&low, p))
}

/// Whether a button with the text `value` names nothing that it does ("Look").
#[must_use]
pub fn is_nameless(value: &str, lang: Lang) -> bool {
    let list = match lang {
        Lang::En => EN_NAMELESS,
        Lang::De => DE_NAMELESS,
    };
    shown(value).iter().any(|text| list.contains(&text.trim_end_matches(['.', '!', '…']).to_lowercase().as_str()))
}

/// What stands in the Help row of a sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HelpRow {
    /// Fixed words: the key that is written there.
    Key(String),
    /// Something the code finds out ("No recovery key yet"): a state, and a state has its place at the foot of the window.
    Computed(String),
}

/// The Help rows that `source` (Rust text) gives a sidebar's plan (`help: "azmail-file-help".to_string(),`), but for the empty ones.
/// Empty for a file that does not build a sidebar from `azul_appkit::sidebar_rules`.
#[must_use]
pub fn sidebar_help(source: &str) -> Vec<HelpRow> {
    if !source.contains("sidebar_rules") {
        return Vec::new();
    }
    let rows = source.lines().filter_map(|line| line.trim_start().strip_prefix("help: "));
    rows.filter_map(|row| {
        let keys: Vec<&str> = row.split('"').skip(1).step_by(2).filter(|text| is_key(text)).collect();
        match keys.first() {
            Some(key) => Some(HelpRow::Key((*key).to_string())),
            None if row.starts_with("String::new()") => None,
            None => Some(HelpRow::Computed(row.trim_end_matches(',').to_string())),
        }
    })
    .collect()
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

/// Whether a text of `value` says an article where a label has none, or "it" for the thing. In German an article after a
/// preposition ("Zurück zu den Domains") and after a comma ("Regeln, die gelten") is none of these.
#[must_use]
pub fn has_article(value: &str, lang: Lang) -> bool {
    shown(value).iter().any(|text| {
        let words: Vec<&str> = text.split_whitespace().collect();
        words.iter().enumerate().any(|(i, word)| {
            let word = bare(word);
            let before = i.checked_sub(1).map_or("", |b| words[b]);
            let after = words.get(i + 1).map_or("", |w| bare(w));
            match lang {
                // "Add A record": the letter is the kind of the DNS record
                Lang::En if word == "A" && matches!(after, "record" | "records") => false,
                Lang::En => EN_ARTICLES.contains(&word.to_lowercase().as_str()),
                Lang::De => {
                    let word = word.to_lowercase();
                    let joins = matches!(word.as_str(), "der" | "einer") && is_noun(bare(before)) && is_noun(after);
                    DE_ARTICLES.contains(&word.as_str())
                        && !joins
                        && !before.ends_with(',')
                        && !DE_BEFORE_ARTICLE.contains(&bare(before).to_lowercase().as_str())
                }
            }
        })
    })
}

/// `word` without the signs around it.
fn bare(word: &str) -> &str {
    word.trim_matches(|c: char| !c.is_alphanumeric())
}

/// German writes a noun with a capital.
fn is_noun(word: &str) -> bool {
    word.starts_with(char::is_uppercase)
}

/// The keys of `entries` that name a button, a title or another label and say an article.
#[must_use]
pub fn with_article(entries: &[Entry], lang: Lang, buttons: &BTreeSet<String>) -> Vec<String> {
    entries
        .iter()
        .filter(|e| buttons.contains(&e.key) || is_label_key(&e.key))
        .filter(|e| has_article(&e.value, lang))
        .map(|e| e.key.clone())
        .collect()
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
        if let Some(phrase) = vague_phrase(&e.value, lang) {
            add(VAGUE, format!("\"{phrase}\" fits every program: say the thing itself"));
        } else if buttons.contains(&e.key) && is_nameless(&e.value, lang) {
            add(VAGUE, "a button that names nothing it does".to_string());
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
