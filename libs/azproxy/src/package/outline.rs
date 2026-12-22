//! What a PHP file declares and what it uses, from its tokens: the functions with their parameters and the place of their bodies, the
//! classes, the names that a piece of code refers to, and whether the file does something when it is read (prints a page, starts the app) or
//! only declares. [`super::split`] works with it. Nothing is run.

use std::collections::{BTreeMap, BTreeSet};

use super::phpscan::{lex, Lexed, Tok, Token};

/// A parameter of a function.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Param {
    pub name: String,
    /// The type as it is written, in lower case, without a namespace; empty when there is none.
    pub kind: String,
    /// `?int`, `int|null` or a default value: it may be left out.
    pub optional: bool,
}

/// A function or a method with a body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Func {
    /// The class with its namespace, for a method.
    pub class: Option<String>,
    /// The name; a function outside of a class has its namespace.
    pub name: String,
    pub line: usize,
    pub params: Vec<Param>,
    /// A parameter is taken by reference, or there may be any number of them.
    pub odd_params: bool,
    pub is_static: bool,
    /// The type of what it returns, as [`Param::kind`].
    pub returns: String,
    /// The bytes between the braces of the body.
    pub body: (usize, usize),
    /// The tokens between the braces.
    tokens: (usize, usize),
}

impl Func {
    /// `Shop\Checkout::begin` or `Shop\begin`.
    #[must_use]
    pub fn full_name(&self) -> String {
        self.class.as_ref().map_or_else(|| self.name.clone(), |class| format!("{class}::{}", self.name))
    }

    /// The name alone, in lower case, as [`Outline::uses`] has it.
    #[must_use]
    pub fn short(&self) -> String {
        short(&self.name)
    }
}

/// A class, a trait, an interface or an enum.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClassAt {
    pub name: String,
    tokens: (usize, usize),
}

/// What code refers to: the names in lower case, without their namespaces.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Uses {
    /// `name(`, `->name(` and `X::name(`.
    pub functions: BTreeSet<String>,
    /// `new X`, `X::`, `extends X`, `implements X`, `use X;` in a class, `instanceof X`, `catch (X`.
    pub classes: BTreeSet<String>,
    /// The classes with the namespace that the code or an import gives them (`stripe\stripeclient`).
    pub full: BTreeSet<String>,
}

/// A file.
#[derive(Clone, Debug, Default)]
pub struct Outline {
    pub functions: Vec<Func>,
    pub classes: Vec<ClassAt>,
    lexed: Lexed,
    /// The imports (`use A\B as C`): the name in this file, and the whole one, both in lower case. An import alone loads nothing.
    imports: BTreeMap<String, String>,
    /// The line of the first thing that the file does when it is read, and what it is; `None` for a file that only declares.
    pub acts: Option<(usize, String)>,
}

/// The last part of a name with a namespace, in lower case.
#[must_use]
pub fn short(name: &str) -> String {
    name.rsplit('\\').next().unwrap_or(name).to_ascii_lowercase()
}

/// Calls that a file may make while it is read without doing anything that is seen: it looks, it loads, it sets itself up.
static QUIET: &[&str] = &[
    "define", "defined", "constant", "require", "require_once", "include", "include_once", "class_exists", "function_exists", "interface_exists", "extension_loaded", "class_alias", "spl_autoload_register", "dirname", "realpath",
    "set_include_path", "get_include_path", "ini_set", "error_reporting", "date_default_timezone_set", "mb_internal_encoding", "setlocale", "is_file", "file_exists", "is_dir", "version_compare", "array", "isset", "empty", "getenv",
    "add_action", "add_filter", "add_shortcode", "register_activation_hook", "register_deactivation_hook", "plugin_dir_path", "plugin_dir_url", "array_merge", "implode", "sprintf", "str_replace", "rtrim", "trim", "strtolower",
];

/// Words before a `(` that are no calls.
static WORDS: &[&str] = &["if", "elseif", "while", "for", "foreach", "switch", "catch", "match", "return", "fn", "function", "use", "declare", "unset", "list", "and", "or", "xor", "clone", "static", "isset", "empty", "array", "exit", "die", "echo", "print"];

fn ident(tokens: &[Token], at: usize) -> Option<&str> {
    match tokens.get(at).map(|token| &token.tok) {
        Some(Tok::Ident(name)) => Some(name.as_str()),
        _ => None,
    }
}

fn op(tokens: &[Token], at: usize, text: &str) -> bool {
    matches!(tokens.get(at).map(|token| &token.tok), Some(Tok::Op(found)) if *found == text)
}

fn word(tokens: &[Token], at: usize, text: &str) -> bool {
    ident(tokens, at).is_some_and(|name| name.eq_ignore_ascii_case(text))
}

/// The name that starts at `at`, with its namespace (`\A\B`, `A\B`), and the token after it.
fn name_at(tokens: &[Token], mut at: usize) -> Option<(String, usize)> {
    let mut name = String::new();
    if op(tokens, at, "\\") {
        at += 1;
    }
    loop {
        name.push_str(ident(tokens, at)?);
        at += 1;
        if op(tokens, at, "\\") && ident(tokens, at + 1).is_some() {
            name.push('\\');
            at += 1;
        } else {
            return Some((name, at));
        }
    }
}

/// The token that closes the bracket at `open`.
fn close_of(tokens: &[Token], open: usize) -> usize {
    let mut depth = 0usize;
    for at in open..tokens.len() {
        match &tokens[at].tok {
            Tok::Op("(" | "[" | "{") => depth += 1,
            Tok::Op(")" | "]" | "}") => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return at;
                }
            }
            _ => {}
        }
    }
    tokens.len()
}

/// The parameters between the brackets at `open` and `close`.
fn params_of(source: &[u8], tokens: &[Token], open: usize, close: usize) -> (Vec<Param>, bool) {
    let mut params = Vec::new();
    let mut odd = false;
    let mut from = open + 1;
    let mut at = from;
    while at <= close && from < close {
        let ends = at == close || op(tokens, at, ",");
        if !ends {
            if matches!(tokens[at].tok, Tok::Op("(" | "[" | "{")) {
                at = close_of(tokens, at);
            }
            at += 1;
            continue;
        }
        let part = &tokens[from..at];
        if let Some(place) = part.iter().position(|token| matches!(token.tok, Tok::Var(_))) {
            let Tok::Var(name) = &part[place].tok else { return (params, odd) };
            // The types, `&` and `...` stand before the variable; the lexer gives no token for some of them.
            let before = part.first().map_or(&[][..], |first| source.get(first.start..part[place].start).unwrap_or(&[]));
            let gap = tokens.get(from.wrapping_sub(1)).map_or(&[][..], |last| source.get(last.end..part[place].start).unwrap_or(&[]));
            odd |= gap.contains(&b'&') || gap.windows(3).any(|three| three == b"...");
            let words: Vec<String> = part[..place].iter().filter_map(|token| if let Tok::Ident(word) = &token.tok { Some(word.to_ascii_lowercase()) } else { None }).filter(|word| !["public", "private", "protected", "readonly"].contains(&word.as_str())).collect();
            let null = words.iter().any(|word| word == "null") || before.contains(&b'?');
            let default = part.get(place + 1).is_some_and(|token| token.tok == Tok::Op("="));
            params.push(Param { name: name.clone(), kind: words.into_iter().filter(|word| word != "null").next_back().unwrap_or_default(), optional: null || default });
        }
        from = at + 1;
        at = from;
    }
    (params, odd)
}

impl Outline {
    /// Reads a file.
    #[must_use]
    pub fn read(source: &[u8]) -> Outline {
        let lexed = lex(source, false);
        let mut out = Outline { lexed, ..Outline::default() };
        let tokens = std::mem::take(&mut out.lexed.tokens);
        let mut namespace = String::new();
        let mut at = 0;
        let mut inside: Option<(String, usize)> = None;
        while at < tokens.len() {
            if inside.as_ref().is_some_and(|(_, end)| at >= *end) {
                inside = None;
            }
            let before = at.checked_sub(1).map(|index| &tokens[index].tok);
            let is_name = matches!(before, Some(Tok::Op("->" | "::" | "\\")));
            if word(&tokens, at, "namespace") && !is_name && !op(&tokens, at + 1, "\\") {
                namespace = name_at(&tokens, at + 1).map_or_else(String::new, |(name, _)| format!("{name}\\"));
            }
            let declares = ["class", "trait", "interface", "enum"].iter().any(|kind| word(&tokens, at, kind)) && !is_name && !matches!(before, Some(Tok::Ident(new)) if new.eq_ignore_ascii_case("new"));
            if declares && inside.is_none() {
                if let Some(name) = ident(&tokens, at + 1) {
                    if let Some(open) = (at + 2..tokens.len()).find(|&index| matches!(tokens[index].tok, Tok::Op("{" | ";" | "("))).filter(|&index| op(&tokens, index, "{")) {
                        let end = close_of(&tokens, open);
                        let name = format!("{namespace}{name}");
                        out.classes.push(ClassAt { name: name.clone(), tokens: (at, end) });
                        inside = Some((name, end));
                        at = open + 1;
                        continue;
                    }
                }
            }
            if word(&tokens, at, "use") && inside.is_none() && !is_name {
                let end = (at..tokens.len()).find(|&index| op(&tokens, index, ";") || op(&tokens, index, "(")).unwrap_or(tokens.len());
                if op(&tokens, end, ";") {
                    out.import(&tokens, at + 1, end);
                    at = end;
                    continue;
                }
            }
            if word(&tokens, at, "function") && !is_name && op(&tokens, at + 2, "(") {
                if let Some(name) = ident(&tokens, at + 1) {
                    let close = close_of(&tokens, at + 2);
                    let body = (close + 1..tokens.len()).find(|&index| matches!(tokens[index].tok, Tok::Op("{" | ";"))).filter(|&index| op(&tokens, index, "{"));
                    if let Some(open) = body {
                        let end = close_of(&tokens, open);
                        let (params, odd_params) = params_of(source, &tokens, at + 2, close);
                        let is_static = (1..=3).any(|back| at >= back && word(&tokens, at - back, "static") && tokens[at - back + 1..at].iter().all(|token| matches!(token.tok, Tok::Ident(_))));
                        let returns = tokens[close + 1..open].iter().filter_map(|token| if let Tok::Ident(word) = &token.tok { Some(word.to_ascii_lowercase()) } else { None }).next_back().unwrap_or_default();
                        let class = inside.as_ref().map(|(class, _)| class.clone());
                        out.functions.push(Func {
                            name: if class.is_some() { name.to_string() } else { format!("{namespace}{name}") },
                            class,
                            line: tokens[at].line,
                            params,
                            odd_params,
                            is_static,
                            returns,
                            body: (tokens[open].end, tokens.get(end).map_or(source.len(), |token| token.start)),
                            tokens: (open + 1, end),
                        });
                        at = end;
                        continue;
                    }
                }
            }
            at += 1;
        }
        out.lexed.tokens = tokens;
        out.acts = out.first_act(source);
        out
    }

    /// Reads the imports of one `use`: `A\B`, `A\B as C`, `A\{B, C as D}`.
    fn import(&mut self, tokens: &[Token], mut at: usize, end: usize) {
        let mut prefix = String::new();
        while at < end {
            let Some((name, after)) = name_at(tokens, at) else {
                at += 1;
                continue;
            };
            if op(tokens, after, "\\") && op(tokens, after + 1, "{") {
                prefix = format!("{name}\\");
                at = after + 2;
                continue;
            }
            let whole = format!("{prefix}{name}").to_ascii_lowercase();
            let (alias, next) = if word(tokens, after, "as") { (ident(tokens, after + 1).map_or_else(|| short(&whole), str::to_ascii_lowercase), after + 2) } else { (short(&whole), after) };
            self.imports.insert(alias, whole);
            at = next;
        }
    }

    /// Adds a class as the code writes it: under its own name when an import gave it another one.
    fn add_class(&self, uses: &mut Uses, written: &str) {
        let lower = written.trim_start_matches('\\').to_ascii_lowercase();
        let whole = if lower.contains('\\') { lower } else { self.imports.get(&lower).cloned().unwrap_or(lower) };
        uses.classes.insert(short(&whole));
        uses.full.insert(whole);
    }

    /// What the tokens of `ranges` refer to.
    fn uses_in(&self, ranges: &[(usize, usize)]) -> Uses {
        let tokens = &self.lexed.tokens;
        let mut uses = Uses::default();
        for &(from, to) in ranges {
            for at in from..to.min(tokens.len()) {
                match &tokens[at].tok {
                    Tok::Ident(name) => {
                        let before = at.checked_sub(1).map(|index| &tokens[index].tok);
                        let lower = name.to_ascii_lowercase();
                        if op(tokens, at + 1, "::") && !["self", "static", "parent"].contains(&lower.as_str()) {
                            let mut start = at;
                            while start >= 2 && op(tokens, start - 1, "\\") && ident(tokens, start - 2).is_some() {
                                start -= 2;
                            }
                            if let Some((class, _)) = name_at(tokens, start) {
                                self.add_class(&mut uses, &class);
                            }
                        }
                        if op(tokens, at + 1, "(") && !WORDS.contains(&lower.as_str()) && !matches!(before, Some(Tok::Ident(word)) if word.eq_ignore_ascii_case("function")) {
                            uses.functions.insert(lower.clone());
                        }
                        // `use` in a class takes a trait; outside of one it is an import, and `function () use (...)` is neither.
                        let takes_trait = lower == "use" && self.classes.iter().any(|class| class.tokens.0 < at && at < class.tokens.1);
                        if takes_trait || ["new", "extends", "instanceof", "implements", "catch"].contains(&lower.as_str()) {
                            let mut next = if lower == "catch" { at + 2 } else { at + 1 };
                            while let Some((class, after)) = name_at(tokens, next) {
                                if !["class", "static", "self", "function", "const"].contains(&class.to_ascii_lowercase().as_str()) {
                                    self.add_class(&mut uses, &class);
                                }
                                if !op(tokens, after, ",") {
                                    break;
                                }
                                next = after + 1;
                            }
                        }
                    }
                    // A callback by its name: `'Shop\Cart::sum'`, `'format_price'`.
                    Tok::Str(Some(text)) if text.len() <= 200 && text.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'\\' | b':')) => {
                        let (class, function) = text.split_once("::").map_or((None, text.as_str()), |(class, function)| (Some(class), function));
                        if let Some(class) = class.filter(|class| !class.is_empty()) {
                            self.add_class(&mut uses, class);
                        }
                        if !function.is_empty() {
                            uses.functions.insert(short(function));
                            uses.classes.insert(short(function));
                        }
                    }
                    _ => {}
                }
            }
        }
        uses
    }

    /// What the body of a function refers to.
    #[must_use]
    pub fn uses_of(&self, function: &Func) -> Uses {
        self.uses_in(&[function.tokens])
    }

    /// What the file refers to outside of the bodies that `left_out` names: its other functions, its classes and its own code.
    #[must_use]
    pub fn uses_without(&self, left_out: &dyn Fn(&Func) -> bool) -> Uses {
        let mut ranges = Vec::new();
        let mut from = 0;
        let mut bodies: Vec<(usize, usize)> = self.functions.iter().filter(|function| left_out(function)).map(|function| function.tokens).collect();
        bodies.sort_unstable();
        for (start, end) in bodies {
            if start > from {
                ranges.push((from, start));
            }
            from = from.max(end);
        }
        ranges.push((from, self.lexed.tokens.len()));
        self.uses_in(&ranges)
    }

    /// The include statements outside of functions: the line, and the bytes from the word to behind the `;`.
    #[must_use]
    pub fn include_statements(&self) -> Vec<(usize, (usize, usize))> {
        let tokens = &self.lexed.tokens;
        let inside = |at: usize| self.functions.iter().any(|function| function.tokens.0 <= at && at < function.tokens.1);
        (0..tokens.len())
            .filter(|&at| ["include", "include_once", "require", "require_once"].iter().any(|kind| word(tokens, at, kind)) && !inside(at))
            // Only a statement of its own can be taken out: `$x = include 'a.php';` cannot.
            .filter(|&at| at.checked_sub(1).is_none_or(|before| matches!(tokens[before].tok, Tok::Op(";" | "{" | "}") | Tok::Open)))
            .filter_map(|at| (at..tokens.len()).find(|&end| op(tokens, end, ";")).map(|end| (tokens[at].line, (tokens[at].start, tokens[end].end))))
            .collect()
    }

    /// The first thing that the file does when it is read, beyond declaring and loading.
    fn first_act(&self, source: &[u8]) -> Option<(usize, String)> {
        let tokens = &self.lexed.tokens;
        let text_at = |from: usize, to: usize| source.get(from..to).is_some_and(|text| text.iter().any(|byte| !byte.is_ascii_whitespace()));
        let Some(first) = tokens.first() else { return text_at(0, source.len()).then(|| (1, "it is a page (text outside of <?php)".to_string())) };
        let start = if source.starts_with(b"\xef\xbb\xbf") { 3 } else { 0 };
        if first.tok != Tok::Open || (text_at(start, first.start) && !source.starts_with(b"#!")) {
            return Some((1, "it is a page (text outside of <?php)".to_string()));
        }
        let mut bodies: Vec<(usize, usize)> = self.functions.iter().map(|function| function.tokens).chain(self.classes.iter().map(|class| class.tokens)).collect();
        bodies.sort_unstable();
        let mut at = 0;
        let mut next = 0;
        while at < tokens.len() {
            while next < bodies.len() && bodies[next].1 <= at {
                next += 1;
            }
            if next < bodies.len() && at >= bodies[next].0 {
                at = bodies[next].1.max(at + 1);
                continue;
            }
            let line = tokens[at].line;
            match &tokens[at].tok {
                Tok::Close => {
                    let end = tokens.get(at + 1).map_or(source.len(), |token| token.start);
                    if text_at(tokens[at].end, end) {
                        return Some((line, "it is a page (text outside of <?php)".to_string()));
                    }
                }
                Tok::Ident(name) => {
                    let lower = name.to_ascii_lowercase();
                    if ["echo", "print", "exit", "die", "new"].contains(&lower.as_str()) {
                        return Some((line, format!("it runs {lower}")));
                    }
                    let declares = matches!(at.checked_sub(1).map(|index| &tokens[index].tok), Some(Tok::Ident(word)) if word.eq_ignore_ascii_case("function"));
                    if op(tokens, at + 1, "(") && !declares && !WORDS.contains(&lower.as_str()) && !QUIET.contains(&lower.as_str()) {
                        return Some((line, format!("it calls {name}()")));
                    }
                }
                _ => {}
            }
            at += 1;
        }
        None
    }
}

#[cfg(test)]
#[path = "outline_test.rs"]
mod tests;
