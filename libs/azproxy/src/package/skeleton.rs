//! The classes, the functions and the brackets of a PHP file, from the tokens of [`lex_full`](super::phpscan::lex_full): what the
//! rewrites of old code (`legacy.rs`) and the review list (`review.rs`) need to know about where a token is. It reads broken code
//! too: a bracket without its partner has none, and nothing here fails.

use super::phpscan::{Tok, Token};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Param {
    pub name: String,
    pub by_ref: bool,
    pub variadic: bool,
    pub optional: bool,
    /// The type as it is written, in lower case and without spaces; empty without one.
    pub kind: String,
    /// `public $x` in a constructor of PHP 8.
    pub promoted: bool,
    /// The token of the variable.
    pub at: usize,
    /// The last token of the parameter.
    pub last: usize,
}

/// A function, a method or a closure (without a name).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Function {
    pub name: Option<String>,
    /// The token of the name, or of the word `function`.
    pub at: usize,
    /// The first token of the declaration: a modifier, or `function`.
    pub start: usize,
    /// The word `function`.
    pub word: usize,
    /// The class in [`Outline::classes`].
    pub class: Option<usize>,
    pub is_static: bool,
    pub is_private: bool,
    pub visibility: Option<String>,
    pub params: Vec<Param>,
    pub open: usize,
    pub close: usize,
    /// A type after the parameters.
    pub returns: bool,
    /// The braces of the body.
    pub body: Option<(usize, usize)>,
}

impl Function {
    /// How many parameters a caller has to give.
    #[must_use]
    pub fn required(&self) -> usize {
        self.params.iter().rposition(|param| !param.optional && !param.variadic).map_or(0, |at| at + 1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Class,
    Interface,
    Trait,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Class {
    /// Empty for an anonymous class.
    pub name: String,
    pub kind: Kind,
    pub extends: Vec<String>,
    pub implements: Vec<String>,
    pub open: usize,
    pub close: usize,
    pub line: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Outline {
    /// For the token of an opening bracket its closing one, and the other way round.
    pub pair: Vec<Option<usize>>,
    pub classes: Vec<Class>,
    pub functions: Vec<Function>,
    pub namespaced: bool,
    function_of: Vec<Option<usize>>,
    class_of: Vec<Option<usize>>,
}

/// The most tokens between the parameters and the body of a function (`use (...)`, a return type).
const MAX_HEAD_TOKENS: usize = 256;

#[must_use]
pub fn op(tokens: &[Token], at: usize, text: &str) -> bool {
    matches!(tokens.get(at), Some(Token { tok: Tok::Op(found), .. }) if *found == text)
}

#[must_use]
pub fn ident(tokens: &[Token], at: usize) -> Option<&str> {
    match tokens.get(at) {
        Some(Token { tok: Tok::Ident(name), .. }) => Some(name),
        _ => None,
    }
}

#[must_use]
pub fn word(tokens: &[Token], at: usize, text: &str) -> bool {
    ident(tokens, at).is_some_and(|name| name.eq_ignore_ascii_case(text))
}

#[must_use]
pub fn var(tokens: &[Token], at: usize) -> Option<&str> {
    match tokens.get(at) {
        Some(Token { tok: Tok::Var(name), .. }) => Some(name),
        _ => None,
    }
}

/// The token before `at`, when there is one: `before(at, 1)` is the last one.
#[must_use]
pub fn before(at: usize, back: usize) -> usize {
    at.checked_sub(back).unwrap_or(usize::MAX)
}

/// The partner of each bracket, in one pass: a `)` or `]` looks for its partner only inside the innermost `{`.
fn pairs(tokens: &[Token]) -> Vec<Option<usize>> {
    #[derive(Default)]
    struct Frame {
        brace: Option<usize>,
        open: Vec<(usize, bool)>,
        round: usize,
        square: usize,
    }
    let mut pair = vec![None; tokens.len()];
    let mut frames = vec![Frame::default()];
    for (at, token) in tokens.iter().enumerate() {
        let Tok::Op(text) = token.tok else { continue };
        let Some(frame) = frames.last_mut() else { break };
        match text {
            "{" => frames.push(Frame { brace: Some(at), ..Frame::default() }),
            "}" if frame.brace.is_some() => {
                if let Some(start) = frames.pop().and_then(|frame| frame.brace) {
                    pair[start] = Some(at);
                    pair[at] = Some(start);
                }
            }
            "(" | "[" => {
                let round = text == "(";
                frame.open.push((at, round));
                *(if round { &mut frame.round } else { &mut frame.square }) += 1;
            }
            ")" | "]" => {
                let wanted = text == ")";
                if (if wanted { frame.round } else { frame.square }) == 0 {
                    continue;
                }
                while let Some((start, round)) = frame.open.pop() {
                    *(if round { &mut frame.round } else { &mut frame.square }) -= 1;
                    if round == wanted {
                        pair[start] = Some(at);
                        pair[at] = Some(start);
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    pair
}

/// `Name`, `A\B` or `\A\B` from `at`: the last part of it, and the token after it.
fn name_at(tokens: &[Token], mut at: usize) -> Option<(String, usize)> {
    let mut last = None;
    loop {
        if op(tokens, at, "\\") {
            at += 1;
        } else if let (Some(name), true) = (ident(tokens, at), last.is_none() || op(tokens, at.wrapping_sub(1), "\\")) {
            last = Some(name.to_string());
            at += 1;
        } else {
            return last.map(|name| (name, at));
        }
    }
}

fn names_from(tokens: &[Token], mut at: usize) -> (Vec<String>, usize) {
    let mut out = Vec::new();
    while let Some((name, next)) = name_at(tokens, at) {
        out.push(name);
        at = next;
        if !op(tokens, at, ",") {
            break;
        }
        at += 1;
    }
    (out, at)
}

static MODIFIERS: [&str; 8] = ["public", "protected", "private", "static", "abstract", "final", "var", "readonly"];

fn params_of(tokens: &[Token], pair: &[Option<usize>], open: usize, close: usize) -> Vec<Param> {
    let mut out: Vec<Param> = Vec::new();
    let (mut by_ref, mut variadic, mut fresh, mut promoted) = (false, false, true, false);
    let mut kind = String::new();
    let mut at = open + 1;
    while at < close {
        match &tokens[at].tok {
            Tok::Op(",") => {
                (by_ref, variadic, fresh, promoted) = (false, false, true, false);
                kind.clear();
            }
            Tok::Op("&") if fresh => by_ref = true,
            Tok::Op("...") if fresh => variadic = true,
            Tok::Var(name) if fresh => {
                out.push(Param { name: name.clone(), by_ref, variadic, optional: false, kind: std::mem::take(&mut kind), promoted, at, last: at });
                fresh = false;
            }
            Tok::Op("=") => {
                if let Some(param) = out.last_mut().filter(|_| !fresh) {
                    param.optional = true;
                }
            }
            // An attribute, a default value, or a type with brackets.
            Tok::Op("(" | "[" | "{") => at = pair[at].unwrap_or(at).min(close.saturating_sub(1)).max(at),
            Tok::Ident(word) if fresh => {
                if ["public", "protected", "private", "readonly"].iter().any(|known| word.eq_ignore_ascii_case(known)) {
                    promoted = true;
                } else {
                    kind.push_str(&word.to_ascii_lowercase());
                }
            }
            Tok::Op(sign @ ("?" | "|" | "\\")) if fresh => kind.push_str(sign),
            _ => {}
        }
        if let Some(param) = out.last_mut().filter(|_| !fresh) {
            param.last = at;
        }
        at += 1;
    }
    out
}

/// Reads the outline of a file.
#[must_use]
pub fn outline(tokens: &[Token]) -> Outline {
    let pair = pairs(tokens);
    let mut out = Outline::default();
    let mut classes_open: Vec<usize> = Vec::new();
    let mut functions_open: Vec<usize> = Vec::new();
    // The start of each body, and where the outer one goes on: the innermost owner of each token, in one pass.
    let mut starts: Vec<(usize, usize, usize)> = Vec::new();
    for at in 0..tokens.len() {
        while classes_open.last().is_some_and(|&class| out.classes[class].close <= at) {
            classes_open.pop();
        }
        while functions_open.last().is_some_and(|&function| out.functions[function].body.map_or(true, |(_, to)| to <= at)) {
            functions_open.pop();
        }
        let Some(name) = ident(tokens, at) else { continue };
        let last = before(at, 1);
        if op(tokens, last, "->") || op(tokens, last, "::") {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        match lower.as_str() {
            "namespace" if !op(tokens, at + 1, "\\") => out.namespaced |= ident(tokens, at + 1).is_some(),
            "class" | "interface" | "trait" => {
                let anonymous = word(tokens, last, "new");
                if !anonymous && ident(tokens, at + 1).is_none() {
                    continue;
                }
                let kind = match lower.as_str() {
                    "interface" => Kind::Interface,
                    "trait" => Kind::Trait,
                    _ => Kind::Class,
                };
                let mut next = if anonymous { at + 1 } else { at + 2 };
                if op(tokens, next, "(") {
                    next = pair[next].map_or(next, |close| close + 1);
                }
                let (mut extends, mut implements) = (Vec::new(), Vec::new());
                if word(tokens, next, "extends") {
                    (extends, next) = names_from(tokens, next + 1);
                }
                if word(tokens, next, "implements") {
                    (implements, next) = names_from(tokens, next + 1);
                }
                if !op(tokens, next, "{") {
                    continue;
                }
                let close = pair[next].unwrap_or(tokens.len());
                classes_open.push(out.classes.len());
                let name = if anonymous { String::new() } else { ident(tokens, at + 1).unwrap_or("").to_string() };
                out.classes.push(Class { name, kind, extends, implements, open: next, close, line: tokens[at].line });
            }
            "function" => {
                let named = if op(tokens, at + 1, "&") { at + 2 } else { at + 1 };
                let (name, open) = match ident(tokens, named) {
                    Some(name) if op(tokens, named + 1, "(") => (Some(name.to_string()), named + 1),
                    _ if op(tokens, named, "(") => (None, named),
                    _ => continue,
                };
                let Some(close) = pair[open] else { continue };
                let mut start = at;
                while start > 0 && ident(tokens, start - 1).is_some_and(|word| MODIFIERS.iter().any(|known| word.eq_ignore_ascii_case(known))) {
                    start -= 1;
                }
                let has = |text: &str| (start..at).any(|index| word(tokens, index, text));
                // The body: the next `{`, over `use (...)` and a return type; a `;` or an end before it is no body.
                let mut next = close + 1;
                let far = tokens.len().min(close + MAX_HEAD_TOKENS);
                while next < far && !op(tokens, next, "{") && !op(tokens, next, ";") && !op(tokens, next, "}") && !op(tokens, next, ")") {
                    next = if op(tokens, next, "(") { pair[next].map_or(next, |close| close) } else { next } + 1;
                }
                let body = if op(tokens, next, "{") { pair[next].map(|close| (next, close)) } else { None };
                let visibility = ["public", "protected", "private"].into_iter().find(|text| has(text)).map(str::to_string);
                // A method lies right in the class body; a function inside a method does not belong to the class.
                let inner = functions_open.last().and_then(|&function| out.functions[function].body).map(|(from, _)| from);
                let class = classes_open.last().copied().filter(|&class| inner.map_or(true, |from| from < out.classes[class].open));
                if let Some((from, to)) = body {
                    starts.push((from, to, out.functions.len()));
                    functions_open.push(out.functions.len());
                }
                out.functions.push(Function {
                    at: if name.is_some() { named } else { at },
                    start,
                    word: at,
                    class: class.filter(|_| name.is_some()),
                    is_static: has("static"),
                    is_private: visibility.as_deref() == Some("private"),
                    visibility,
                    params: params_of(tokens, &pair, open, close),
                    returns: op(tokens, close + 1, ":"),
                    open,
                    close,
                    body,
                    name,
                });
            }
            _ => {}
        }
    }
    out.pair = pair;
    out.function_of = owners(tokens.len(), &starts);
    let bodies: Vec<(usize, usize, usize)> = out.classes.iter().enumerate().map(|(index, class)| (class.open, class.close, index)).collect();
    out.class_of = owners(tokens.len(), &bodies);
    out
}

/// The innermost of the bodies (`from`, `to`, number; in the order of `from`) that holds each token.
fn owners(count: usize, bodies: &[(usize, usize, usize)]) -> Vec<Option<usize>> {
    let mut bodies = bodies.to_vec();
    bodies.sort_unstable();
    let mut out = vec![None; count];
    let mut open: Vec<(usize, usize)> = Vec::new();
    let mut next = 0;
    for (at, slot) in out.iter_mut().enumerate() {
        while open.last().is_some_and(|&(to, _)| to <= at) {
            open.pop();
        }
        *slot = open.last().map(|&(_, number)| number);
        while let Some(&(_, to, number)) = bodies.get(next).filter(|(from, _, _)| *from <= at) {
            open.push((to, number));
            next += 1;
        }
    }
    out
}

impl Outline {
    /// The innermost function whose body holds the token.
    #[must_use]
    pub fn function_at(&self, at: usize) -> Option<&Function> {
        self.function_of.get(at).copied().flatten().map(|number| &self.functions[number])
    }

    /// The innermost class whose body holds the token.
    #[must_use]
    pub fn class_at(&self, at: usize) -> Option<&Class> {
        self.class_of.get(at).copied().flatten().map(|number| &self.classes[number])
    }

    /// The arguments of the call whose `(` is at `open`: the token spans, `to` not in it.
    #[must_use]
    pub fn arguments(&self, tokens: &[Token], open: usize) -> Vec<(usize, usize)> {
        let Some(close) = self.pair.get(open).copied().flatten() else { return Vec::new() };
        let mut out = Vec::new();
        let mut start = open + 1;
        let mut at = start;
        while at < close {
            match tokens[at].tok {
                Tok::Op(",") => {
                    out.push((start, at));
                    start = at + 1;
                }
                Tok::Op("(" | "[" | "{") => at = self.pair[at].unwrap_or(at),
                _ => {}
            }
            at += 1;
        }
        if start < close {
            out.push((start, close));
        }
        out
    }
}

#[cfg(test)]
#[path = "skeleton_test.rs"]
mod tests;
