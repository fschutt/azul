//! The finders for Rust.

use std::{collections::BTreeMap, ops::Range};

use azul_srcgate::{Located, Tok};

use crate::marks::{announces_a_text, filled_in, is_a_constant, is_a_shell, is_for_a_shell};

static FORMATS: &[&str] = &["eprint", "eprintln", "format", "format_args", "print", "println", "write", "writeln"];

/// So many tokens back can the name of the shell stand: `Command::new("powershell")`, then a line with the other arguments.
const NAME_OF_THE_SHELL: usize = 60;

fn is(t: &[Located], at: usize, sign: char) -> bool {
    t.get(at).is_some_and(|x| x.tok.is_punct(sign))
}

fn ident(t: &[Located], at: usize) -> Option<&str> {
    t.get(at)?.tok.ident()
}

fn string(t: &[Located], at: usize) -> Option<&str> {
    match &t.get(at)?.tok {
        Tok::Str(text) => Some(text),
        Tok::Ident(_) | Tok::Punct(_) => None,
    }
}

/// Whether `at` is a text of a format macro: `format!(HERE, name)`, `write!(out, HERE)`.
fn is_a_format(t: &[Located], at: usize) -> bool {
    let mut depth = 0;
    for k in (at.saturating_sub(12)..at).rev() {
        match t[k].tok {
            Tok::Punct(')' | ']') => depth += 1,
            Tok::Punct('(' | '[') if depth > 0 => depth -= 1,
            Tok::Punct('(' | '[') => return k >= 2 && is(t, k - 1, '!') && ident(t, k - 2).is_some_and(|name| FORMATS.contains(&name)),
            Tok::Punct(';' | '{' | '}') => return false,
            Tok::Punct(_) | Tok::Ident(_) | Tok::Str(_) => {}
        }
    }
    false
}

/// What a text in the code becomes: is it for a shell, and is a value filled in.
struct Text {
    for_a_shell: bool,
    has_a_value: bool,
}

fn text(t: &[Located], at: usize) -> Option<Text> {
    let text = string(t, at)?;
    Some(if is_a_format(t, at) {
        let (text, has_a_value) = filled_in(text);
        Text { for_a_shell: is_for_a_shell(&text), has_a_value }
    } else {
        Text { for_a_shell: is_for_a_shell(text), has_a_value: false }
    })
}

/// The parts of a file from one `fn` to the next.
fn functions(t: &[Located]) -> Vec<Range<usize>> {
    let starts = std::iter::once(0).chain((0..t.len()).filter(|at| ident(t, *at) == Some("fn")));
    let ends = (0..t.len()).filter(|at| ident(t, *at) == Some("fn")).chain(std::iter::once(t.len()));
    starts.zip(ends).map(|(start, end)| start..end).collect()
}

/// The variable that the text at `at` goes into: `script` in `script.push_str("...")` and in `let mut script = String::from("...")`. The second
/// value says that the variable begins with this text.
fn variable_of(t: &[Located], at: usize) -> Option<(&str, bool)> {
    let mut k = at.checked_sub(1)?;
    loop {
        match &t[k].tok {
            Tok::Punct('=') => return ident(t, k.checked_sub(1)?).map(|name| (name, true)),
            Tok::Ident(name) if name == "push_str" => return ident(t, k.checked_sub(2)?).map(|name| (name, false)),
            Tok::Punct('(' | '&' | '!' | ':') => {}
            Tok::Ident(name) if matches!(name.as_str(), "String" | "from" | "format" | "concat") => {}
            Tok::Punct(_) | Tok::Ident(_) | Tok::Str(_) => return None,
        }
        k = k.checked_sub(1)?;
    }
}

/// The variables of a function that hold text for a shell: they begin with such a text, or at least half of the texts that go into them are such, or
/// they have the name `script`.
fn holders<'a>(t: &'a [Located], function: &Range<usize>) -> Vec<&'a str> {
    let mut votes: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for at in function.clone() {
        let (Some(text), Some((name, begins))) = (text(t, at), variable_of(t, at)) else { continue };
        let (all, for_a_shell) = votes.entry(name).or_default();
        *all += 1;
        *for_a_shell += usize::from(text.for_a_shell) * if begins { 3 } else { 1 };
    }
    let mut names: Vec<&str> = votes.into_iter().filter(|(_, (all, yes))| *yes > 0 && yes * 2 >= *all).map(|(name, _)| name).collect();
    names.push("script");
    names
}

/// The constants of a file that hold text for a shell.
fn shell_constants(t: &[Located]) -> Vec<&str> {
    let declared = (0..t.len()).filter(|at| matches!(ident(t, *at), Some("const" | "static")));
    let with_text = declared.filter(|at| (*at..t.len().min(at + 12)).any(|k| string(t, k).is_some_and(is_for_a_shell)));
    with_text.filter_map(|at| ident(t, at + 1)).collect()
}

/// Whether the thing at `at` is a value: no text, no constant.
fn is_a_value(t: &[Located], at: usize) -> bool {
    match t.get(at).map(|x| &x.tok) {
        Some(Tok::Ident(name)) => !is_a_constant(name),
        Some(Tok::Str(_) | Tok::Punct(_)) | None => false,
    }
}

/// The lines where a value goes into a text for a shell.
pub fn values_in_shell_text(t: &[Located]) -> Vec<usize> {
    let constants = shell_constants(t);
    let mut found = Vec::new();
    for function in functions(t) {
        let holders = holders(t, &function);
        for at in function.clone() {
            let is_found = match &t[at].tok {
                Tok::Str(_) => text(t, at).is_some_and(|text| text.for_a_shell && (text.has_a_value || is_added_to(t, at) || is_method(t, at + 2, "replace"))),
                Tok::Ident(name) if name == "join" && is_method(t, at, "join") => string(t, at + 2).is_some_and(|between| between.trim() == "&&"),
                Tok::Ident(name) if name == "replace" => is_method(t, at, "replace") && at >= 2 && ident(t, at - 2).is_some_and(|name| constants.contains(&name)),
                Tok::Ident(name) if matches!(name.as_str(), "push_str" | "insert_str" | "push") => {
                    is_method(t, at, name) && at >= 2 && ident(t, at - 2).is_some_and(|name| holders.contains(&name)) && !is(t, at.wrapping_sub(3), '.') && is_pushed(t, at + 2)
                }
                Tok::Ident(_) | Tok::Punct(_) => false,
            };
            if is_found {
                found.push(t[at].line);
            }
        }
    }
    found
}

/// `.name(`
fn is_method(t: &[Located], at: usize, name: &str) -> bool {
    ident(t, at) == Some(name) && at >= 1 && is(t, at - 1, '.') && is(t, at + 1, '(')
}

/// `"text" + value`, `"text".to_string() + value` and `value + "text"`.
fn is_added_to(t: &[Located], at: usize) -> bool {
    let is_wrapping = |k: usize| is(t, k, ')') || is(t, k, '(') || is(t, k, '.') || ident(t, k).is_some_and(makes_a_string);
    let behind = (at + 1..t.len()).find(|k| !is_wrapping(*k)).filter(|k| is(t, *k, '+'));
    if behind.is_some_and(|plus| is_a_value(t, if is(t, plus + 1, '&') { plus + 2 } else { plus + 1 })) {
        return true;
    }
    let plus = if at >= 2 && is(t, at - 1, '&') { at - 2 } else { at.saturating_sub(1) };
    if plus == 0 || !is(t, plus, '+') {
        return false;
    }
    if !is(t, plus - 1, ')') {
        return is_a_value(t, plus - 1);
    }
    // `quote(name) + "text"`: what stands before the brackets says whether it is a text of ours
    let mut depth = 0;
    let open = (0..plus).rev().find(|k| {
        depth += i32::from(is(t, *k, ')')) - i32::from(is(t, *k, '('));
        depth == 0
    });
    open.and_then(|open| ident(t, open.checked_sub(1)?)).is_some_and(|name| !makes_a_string(name))
}

/// The words that only turn a text of ours into a `String`.
fn makes_a_string(name: &str) -> bool {
    matches!(name, "to_string" | "to_owned" | "into" | "String" | "from")
}

/// Whether the first argument, at `at`, puts a value into a text that is for a shell. A text with marks of its own is counted where it stands.
fn is_pushed(t: &[Located], at: usize) -> bool {
    let at = (at..t.len()).find(|k| !is(t, *k, '&') && !is(t, *k, '*')).unwrap_or(at);
    if ident(t, at) == Some("format") && is(t, at + 1, '!') {
        return text(t, at + 3).is_none_or(|text| text.has_a_value && !text.for_a_shell);
    }
    is_a_value(t, at)
}

/// The lines where a shell is started with a text that was put together: `Command::new("sh").arg("-c").arg(text)`.
pub fn shells_with_a_made_text(t: &[Located]) -> Vec<usize> {
    let mut found = Vec::new();
    for function in functions(t) {
        for at in function.clone().filter(|at| string(t, *at).is_some_and(announces_a_text)) {
            let before = at.saturating_sub(NAME_OF_THE_SHELL).max(function.start)..at;
            if !before.clone().any(|k| string(t, k).is_some_and(is_a_shell)) {
                continue;
            }
            // over `)`, `.arg(`, `String::from(` to the text itself
            let next = (at + 1..function.end).find(|k| match &t[*k].tok {
                Tok::Punct(sign) => !")(.,&[!:".contains(*sign),
                Tok::Ident(name) => !matches!(name.as_str(), "arg" | "args" | "to_string" | "to_owned" | "into" | "String" | "OsString" | "OsStr" | "from" | "new" | "vec"),
                Tok::Str(_) => true,
            });
            let Some(next) = next else { continue };
            let is_counted = ident(t, next) == Some("format") && text(t, next + 3).is_some_and(|text| text.for_a_shell && text.has_a_value);
            if is_a_value(t, next) && !is_counted {
                found.push(t[at].line);
            }
        }
    }
    found
}
