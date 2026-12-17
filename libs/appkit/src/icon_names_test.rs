//! Every icon an app asks for must be a Material icon that azul draws. A name the icon set
//! lacks draws nothing and says nothing: an empty box where the picture belongs. This sweep
//! reads the source of the kit and of every app. It checks each icon name it finds against the
//! names azul registers (`material-icons`, the list azul-layout's `icons` feature registers)
//! and the kit's own vector icons ([`crate::icons::KIT_SVG_ICONS`]).
//!
//! A string literal stands for an icon name when it is
//!
//! - an argument for a parameter named like an icon (`icon`, `glyph`, `icon_name`,
//!   `trailing_icon`) of a function, method or closure the call can reach: one the file defines
//!   or brings in with `use`, one of its own crate, or a `pub` one of the kit, of azul's widgets
//!   and `Dom::create_icon` (a `button` of another crate that takes an icon is no `button` here);
//! - the value of a field, a `let` or a parameter named like that (`icon: "inbox"`,
//!   `let play_icon = if on { "pause" } else { "play_arrow" }`);
//! - a value an `icon` or `glyph` function returns (`Kind::Mail => "mail"`).
//!
//! An icon spec can be a fallback list (`system:arrow-right,chevron_right`). An entry with a pack
//! (`ios:open_menu`) belongs to that pack and is not checked. The others are Material names.
//!
//! The sweep does not see a name built at run time. It does not see a name that travels through
//! a table without the word icon near it. It leaves out the test modules and the test files.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use crate::l10n_check::{rust_files, without_test_module};

/// What a callee name stands for: the positions of its icon parameters (after a method's
/// `self`, as a call spells them) and whether it is a method.
type Signatures = BTreeMap<String, BTreeSet<(usize, bool)>>;

/// The icon takers a call can mean, by the name in the call and whether the call spells a path
/// before it (`ribbon::button(..)`): what its file, its crate and the public functions of every
/// crate say that the name is.
type Takers<'a> = &'a dyn Fn(&str, bool) -> Option<BTreeSet<(usize, bool)>>;

/// The functions, methods and closures the sweep sees defined, and who can call each. A name
/// means what the file that calls it makes of it: a function or a closure the file defines
/// itself (the `button` closure of a window is not the `button` of the ribbon), and what it
/// brings in with `use`: a `pub` function of any crate or a function of its own crate. Where a
/// file defines a name and does not bring it in, the name is its own definition and no other.
#[derive(Default)]
struct Callees {
    /// The `pub` functions and methods: a file of any crate can call them.
    public: Signatures,
    /// The other functions (private, `pub(crate)`), by the crate that defines them: the files
    /// of that crate call them.
    private: BTreeMap<String, Signatures>,
    /// Every name a file defines, by the label of the file: a function, a method or a closure,
    /// an icon taker or not.
    own: BTreeMap<String, Signatures>,
    /// The names a file brings in with `use`, by the label of the file.
    imported: BTreeMap<String, BTreeSet<String>>,
}

impl Callees {
    /// The callees `code`, the code of the file `label`, defines.
    fn add(&mut self, label: &str, code: &str) {
        let krate = label.split('/').next().unwrap_or(label);
        self.imported.entry(label.to_string()).or_default().extend(imports_in(code));
        for callee in callees_in(code) {
            let positions = icon_positions(callee.params);
            let own = self.own.entry(label.to_string()).or_default().entry(callee.name.to_string()).or_default();
            if let Some((positions, method)) = &positions {
                own.extend(positions.iter().map(|&position| (position, *method)));
            }
            let Some((positions, method)) = positions else { continue };
            if callee.closure {
                continue;
            }
            let into = if callee.public { &mut self.public } else { self.private.entry(krate.to_string()).or_default() };
            into.entry(callee.name.to_string()).or_default().extend(positions.into_iter().map(|position| (position, method)));
        }
    }

    /// The icon parameters a call to `name` in the file `label` can mean; `None` when it
    /// reaches no icon taker. A call that spells a path (`ribbon::button(..)`, `Self::name(..)`)
    /// names a function of another place: what the file defines under that name does not
    /// shadow the others. A file that brings in a whole module (`use x::*`) may have any name of
    /// it.
    fn takers(&self, label: &str, name: &str, qualified: bool) -> Option<BTreeSet<(usize, bool)>> {
        let own = self.own.get(label).and_then(|file| file.get(name));
        let mut found = own.cloned().unwrap_or_default();
        let brought_in =
            qualified || self.imported.get(label).is_some_and(|names| names.contains(name) || names.contains(GLOB));
        if own.is_none() || brought_in {
            let krate = label.split('/').next().unwrap_or(label);
            found.extend(self.public.get(name).into_iter().flatten().copied());
            found.extend(self.private.get(krate).and_then(|signatures| signatures.get(name)).into_iter().flatten().copied());
        }
        (!found.is_empty()).then_some(found)
    }
}

/// What `imports_in` records for a `use` of a whole module (`use azul_appkit::ribbon::*`).
const GLOB: &str = "*";

/// Callees that take too many different things to say what their parameter is: a widget's
/// `Foo::new(icon, ..)` and a process's `Command::new("git")` are both `new`.
static TOO_GENERIC: [&str; 3] = ["new", "create", "app"];

/// An icon spec a source hands to something that takes one.
struct Found {
    line: usize,
    spec: String,
    taker: String,
}

/// Does a parameter, a field or a variable of this name hold an icon name?
fn names_an_icon(name: &str) -> bool {
    matches!(name, "icon" | "glyph" | "icon_name")
        || name.ends_with("_icon")
        || name.ends_with("_glyph")
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// The length of the raw string that starts at `at` (`r"..."`, `r#"..."#`), if one does.
fn raw_string_len(chars: &[char], at: usize) -> Option<usize> {
    if chars[at] != 'r' {
        return None;
    }
    let hashes = chars[at + 1..].iter().take_while(|&&c| c == '#').count();
    let quote = at + 1 + hashes;
    if chars.get(quote) != Some(&'"') {
        return None;
    }
    let end = (quote + 1..chars.len()).find(|&k| {
        chars[k] == '"'
            && chars
                .get(k + 1..k + 1 + hashes)
                .is_some_and(|tail| tail.iter().all(|&c| c == '#'))
    })?;
    Some(end + hashes + 1 - at)
}

/// `text` up to its test module, with its comments, its raw strings and its character
/// literals blanked out. Newlines stay, so a line number is still the line number.
fn code_of(text: &str) -> String {
    let chars: Vec<char> = without_test_module(text).chars().collect();
    let blank = |c: char| if c == '\n' { '\n' } else { ' ' };
    let mut out = String::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        let (c, next) = (chars[i], chars.get(i + 1).copied());
        if c == '/' && next == Some('/') {
            while i < chars.len() && chars[i] != '\n' {
                out.push(' ');
                i += 1;
            }
        } else if c == '/' && next == Some('*') {
            out.push_str("  ");
            i += 2;
            while i < chars.len() && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
                out.push(blank(chars[i]));
                i += 1;
            }
            out.push_str("  ");
            i += 2;
        } else if c == '"' {
            out.push('"');
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    out.push('\\');
                    i += 1;
                }
                out.push(chars[i]);
                i += 1;
            }
            out.push('"');
            i += 1;
        } else if let Some(len) = raw_string_len(&chars, i).filter(|_| !out.ends_with(is_word)) {
            out.push('"');
            out.extend(chars[i + 1..i + len - 1].iter().map(|&c| blank(c)));
            out.push('"');
            i += len;
        } else if c == '\'' {
            // 'x' and '\n' are characters, 'a is a lifetime.
            let close = if next == Some('\\') {
                (i + 2..(i + 12).min(chars.len())).find(|&k| chars[k] == '\'')
            } else if chars.get(i + 2) == Some(&'\'') {
                Some(i + 2)
            } else {
                None
            };
            if let Some(close) = close {
                out.extend(std::iter::repeat_n(' ', close + 1 - i));
                i = close + 1;
            } else {
                out.push('\'');
                i += 1;
            }
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

/// The line (from 1) of the byte `at`.
fn line_of(code: &str, at: usize) -> usize {
    1 + code.as_bytes()[..at].iter().filter(|&&c| c == b'\n').count()
}

fn skip_space(code: &str, mut at: usize) -> usize {
    let b = code.as_bytes();
    while at < b.len() && b[at].is_ascii_whitespace() {
        at += 1;
    }
    at
}

/// The identifier that starts at `at` (empty when none does).
fn word_at(code: &str, at: usize) -> &str {
    let b = code.as_bytes();
    let len = b[at..].iter().take_while(|&&c| is_word_byte(c)).count();
    &code[at..at + len]
}

/// The index after the string literal whose opening quote is at `at`.
fn after_string(b: &[u8], at: usize) -> usize {
    let mut i = at + 1;
    while i < b.len() && b[i] != b'"' {
        i += if b[i] == b'\\' { 2 } else { 1 };
    }
    (i + 1).min(b.len())
}

/// The index of the bracket that closes the one at `open`.
fn closing(code: &str, open: usize) -> Option<usize> {
    let b = code.as_bytes();
    let mut depth = 0usize;
    let mut i = open;
    while i < b.len() {
        match b[i] {
            b'"' => i = after_string(b, i) - 1,
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// The index after the generics `<...>` that start at `open`.
fn after_angles(b: &[u8], open: usize) -> usize {
    let mut depth = 0usize;
    for (i, &c) in b.iter().enumerate().skip(open) {
        match c {
            b'<' => depth += 1,
            b'>' if b[i - 1] != b'-' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
    }
    b.len()
}

/// `list` cut at the commas outside brackets and strings, each piece trimmed. With `angles`
/// the `<...>` of a type hold commas too (`->` is no bracket).
fn split_list(list: &str, angles: bool) -> Vec<&str> {
    let b = list.as_bytes();
    let (mut depth, mut start, mut i) = (0usize, 0usize, 0usize);
    let mut parts = Vec::new();
    while i < b.len() {
        match b[i] {
            b'"' => i = after_string(b, i) - 1,
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b'<' if angles => depth += 1,
            b'>' if angles && i > 0 && b[i - 1] != b'-' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                parts.push(list[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    let last = list[start..].trim();
    if !last.is_empty() {
        parts.push(last);
    }
    parts
}

fn is_receiver(param: &str) -> bool {
    let p = param.trim();
    p == "self"
        || p == "mut self"
        || p.starts_with("self:")
        || (p.starts_with('&') && p.ends_with("self"))
}

/// The name a parameter binds (`mut icon: &str` is `icon`).
fn param_name(param: &str) -> &str {
    let pattern = param.split(':').next().unwrap_or(param).trim();
    pattern.strip_prefix("mut ").unwrap_or(pattern).trim()
}

/// Where in `params` an icon name goes, and whether the first one is `self`.
fn icon_positions(params: &str) -> Option<(Vec<usize>, bool)> {
    let params = split_list(params, true);
    let method = params.first().is_some_and(|p| is_receiver(p));
    let skip = usize::from(method);
    let positions: Vec<usize> = params
        .iter()
        .enumerate()
        .skip(skip)
        .filter(|(_, p)| names_an_icon(param_name(p)))
        .map(|(i, _)| i - skip)
        .collect();
    (!positions.is_empty()).then_some((positions, method))
}

/// The names `code` brings in with `use` (every word of a `use` item).
fn imports_in(code: &str) -> BTreeSet<String> {
    let b = code.as_bytes();
    let mut names = BTreeSet::new();
    let mut from = 0;
    while let Some(at) = code[from..].find("use ") {
        let at = from + at;
        from = at + 4;
        if at > 0 && is_word_byte(b[at - 1]) {
            continue;
        }
        let end = code[at..].find(';').map_or(code.len(), |semi| at + semi);
        let item = &code[at + 4..end];
        names.extend(item.split(|c: char| !is_word(c)).filter(|word| !word.is_empty()).map(str::to_string));
        // a whole module of another place (`super::*` and `self::*` are the file's own neighbours: the crate's own functions already)
        let path = item.trim_start();
        if item.contains('*') && !path.starts_with("super") && !path.starts_with("self") {
            names.insert(GLOB.to_string());
        }
        from = end;
    }
    names
}

/// A function, a method or a closure as the source spells it.
struct Callee<'a> {
    name: &'a str,
    /// What stands between the parentheses of its parameters.
    params: &'a str,
    /// Written `pub` (not `pub(crate)`): a file of any crate can call it.
    public: bool,
    closure: bool,
}

/// Does the `fn` that follows `before` stand under a plain `pub` (`pub fn`, `pub const fn`,
/// `pub unsafe extern "C" fn`)? `pub(crate)` ends in a bracket and is not it.
fn is_public(before: &str) -> bool {
    let mut before = before.trim_end();
    loop {
        let shorter = ["const", "async", "unsafe", "default", "extern"]
            .iter()
            .find_map(|word| before.strip_suffix(word).filter(|rest| !rest.ends_with(is_word)))
            .or_else(|| {
                // `extern "C"`: a quoted ABI before the `fn`
                let rest = before.strip_suffix('"')?;
                let quote = rest.rfind('"')?;
                rest[..quote].trim_end().strip_suffix("extern")
            });
        match shorter {
            Some(rest) => before = rest.trim_end(),
            None => break,
        }
    }
    before.strip_suffix("pub").is_some_and(|rest| !rest.ends_with(is_word))
}

/// The functions, methods and closures `code` defines.
fn callees_in(code: &str) -> Vec<Callee<'_>> {
    let b = code.as_bytes();
    let mut found = Vec::new();
    // `fn name<..>(..)`
    let mut from = 0;
    while let Some(at) = code[from..].find("fn ") {
        let at = from + at;
        from = at + 3;
        if at > 0 && is_word_byte(b[at - 1]) {
            continue;
        }
        let name_at = skip_space(code, at + 3);
        let name = word_at(code, name_at);
        if name.is_empty() {
            continue;
        }
        let mut open = skip_space(code, name_at + name.len());
        if b.get(open) == Some(&b'<') {
            open = skip_space(code, after_angles(b, open));
        }
        if b.get(open) != Some(&b'(') {
            continue;
        }
        if let Some(close) = closing(code, open) {
            found.push(Callee { name, params: &code[open + 1..close], public: is_public(&code[..at]), closure: false });
        }
    }
    // `let name = |params|` and `let name = move |params|`
    let mut from = 0;
    while let Some(at) = code[from..].find("let ") {
        let at = from + at;
        from = at + 4;
        if at > 0 && is_word_byte(b[at - 1]) {
            continue;
        }
        let mut name_at = skip_space(code, at + 4);
        if code[name_at..].starts_with("mut ") {
            name_at = skip_space(code, name_at + 4);
        }
        let name = word_at(code, name_at);
        let mut bar = skip_space(code, name_at + name.len());
        if name.is_empty() || b.get(bar) != Some(&b'=') {
            continue;
        }
        bar = skip_space(code, bar + 1);
        if code[bar..].starts_with("move ") {
            bar = skip_space(code, bar + 5);
        }
        if b.get(bar) != Some(&b'|') {
            continue;
        }
        if let Some(end) = code[bar + 1..].find('|') {
            found.push(Callee { name, params: &code[bar + 1..bar + 1 + end], public: false, closure: true });
        }
    }
    found
}

/// The string `arg` is as a whole, with the wrappers that make an `AzString` or a `String` of
/// it (`"mail".into()`, `AzString::from("mail")`, `&"mail"`).
fn literal_of(arg: &str) -> Option<&str> {
    let mut arg = arg.trim().trim_start_matches('&').trim();
    for wrapper in ["AzString::from_const_str(", "AzString::from(", "String::from(", "Into::into("] {
        if let Some(inner) = arg.strip_prefix(wrapper).and_then(|a| a.strip_suffix(')')) {
            arg = inner.trim();
            break;
        }
    }
    let rest = arg.strip_prefix('"')?;
    let end = rest.find('"')?;
    matches!(rest[end + 1..].trim(), "" | ".into()" | ".to_string()" | ".to_owned()")
        .then_some(&rest[..end])
}

/// The strings `expr` evaluates to: all of it when it is one string, else the strings that
/// stand where a block or a match arm ends in a value (`if on { "pause" } else { "play" }`,
/// `Kind::Mail => "mail",`). A string in a condition or a pattern is not one of them.
fn value_literals(expr: &str) -> Vec<&str> {
    let expr = expr.trim();
    if let Some(literal) = literal_of(expr) {
        return vec![literal];
    }
    let b = expr.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'"' {
            i += 1;
            continue;
        }
        let end = after_string(b, i);
        let before = expr[..i].trim_end();
        let after = expr.get(end..).unwrap_or("").trim_start();
        let in_value_position = before.ends_with('{') || before.ends_with("=>");
        if in_value_position && (after.is_empty() || after.starts_with(['}', ',', ';'])) {
            if let Some(literal) = expr.get(i + 1..end.saturating_sub(1)) {
                found.push(literal);
            }
        }
        i = end;
    }
    found
}

/// The index where the expression that starts at `from` ends: a `,` or `;` outside brackets,
/// or the bracket that closes the list it is in.
fn expr_end(code: &str, from: usize) -> usize {
    let b = code.as_bytes();
    let mut depth = 0usize;
    let mut i = from;
    while i < b.len() {
        match b[i] {
            b'"' => i = after_string(b, i) - 1,
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                if depth == 0 {
                    return i;
                }
                depth -= 1;
            }
            b',' | b';' if depth == 0 => return i,
            _ => {}
        }
        i += 1;
    }
    b.len()
}

/// The icon specs `code` hands to a parameter, a field or a variable that takes one.
fn icon_literals(code: &str, takers: Takers<'_>) -> Vec<Found> {
    let b = code.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'"' {
            i = after_string(b, i);
            continue;
        }
        if !is_word_byte(b[i]) || (i > 0 && is_word_byte(b[i - 1])) {
            i += 1;
            continue;
        }
        let start = i;
        let name = word_at(code, start);
        i += name.len();
        let at = skip_space(code, i);
        let next = b.get(at).copied();
        // An argument for an icon parameter: `button(app, "mail", ..)`.
        if next == Some(b'(') && !TOO_GENERIC.contains(&name) {
            let qualified = start >= 2 && &b[start - 2..start] == b"::";
            if let (Some(takes), Some(close)) = (takers(name, qualified), closing(code, at)) {
                let args = split_list(&code[at + 1..close], false);
                let method_call = start > 0 && b[start - 1] == b'.';
                for (position, method) in takes {
                    let index = match (method, method_call) {
                        (true, true) | (false, false) => position,
                        (true, false) => position + 1,
                        (false, true) => continue,
                    };
                    let Some(arg) = args.get(index) else { continue };
                    for spec in value_literals(arg) {
                        found.push(Found {
                            line: line_of(code, start),
                            spec: spec.to_string(),
                            taker: format!("`{name}`, argument {}", index + 1),
                        });
                    }
                }
            }
        }
        // A field, a variable or a parameter that holds one: `icon: "mail"`, `let icon = ..`.
        if names_an_icon(name) && matches!(next, Some(b':' | b'=')) {
            let after = at + 1;
            let second = b.get(after).copied();
            let is_path = next == Some(b':') && second == Some(b':');
            let is_compare = next == Some(b'=') && matches!(second, Some(b'=' | b'>'));
            if !is_path && !is_compare {
                let expr = &code[after..expr_end(code, after)];
                let expr = expr.split_once(" = ").map_or(expr, |(_, value)| value);
                for spec in value_literals(expr) {
                    found.push(Found {
                        line: line_of(code, start),
                        spec: spec.to_string(),
                        taker: format!("`{name}`"),
                    });
                }
            }
        }
    }
    found.extend(icon_functions(code));
    found
}

/// The values the functions named for an icon return: `fn icon(self) -> &'static str`.
fn icon_functions(code: &str) -> Vec<Found> {
    let b = code.as_bytes();
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = code[from..].find("fn ") {
        let at = from + at;
        from = at + 3;
        if at > 0 && is_word_byte(b[at - 1]) {
            continue;
        }
        let name_at = skip_space(code, at + 3);
        let name = word_at(code, name_at);
        if !(name.contains("icon") || name.contains("glyph")) {
            continue;
        }
        let mut open = skip_space(code, name_at + name.len());
        if b.get(open) == Some(&b'<') {
            open = skip_space(code, after_angles(b, open));
        }
        if b.get(open) != Some(&b'(') {
            continue;
        }
        let Some(close) = closing(code, open) else { continue };
        let rest = &code[close + 1..];
        let (Some(brace), semi) = (rest.find('{'), rest.find(';')) else { continue };
        if semi.is_some_and(|semi| semi < brace) {
            continue;
        }
        let returns = &rest[..brace];
        if !(returns.contains("str") || returns.contains("String")) {
            continue;
        }
        let body = close + 1 + brace;
        let Some(end) = closing(code, body) else { continue };
        for spec in value_literals(&code[body..=end]) {
            found.push(Found {
                line: line_of(code, body),
                spec: spec.to_string(),
                taker: format!("what `{name}` returns"),
            });
        }
    }
    found
}

/// The Material names an icon spec asks for: its entries without a pack. `None` when the text
/// is no icon spec at all (a sentence, a path, a name with a hyphen).
fn material_entries(spec: &str) -> Option<Vec<&str>> {
    let mut names = Vec::new();
    for entry in spec.split(',').map(str::trim) {
        if entry.contains(':') {
            continue;
        }
        let shaped = entry.starts_with(|c: char| c.is_ascii_lowercase())
            && entry.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if !shaped {
            return None;
        }
        names.push(entry);
    }
    Some(names)
}

/// The icon names `sources` (a label and the code of each file) hand over that `known` lacks,
/// each as `label:line: ...`, and how many names were checked in all.
fn unknown_icons(
    sources: &[(String, String)],
    callees: &Callees,
    known: &BTreeSet<&str>,
) -> (usize, Vec<String>) {
    let mut checked = 0;
    let mut unknown = Vec::new();
    for (label, code) in sources {
        for Found { line, spec, taker } in icon_literals(code, &|name, qualified| callees.takers(label, name, qualified)) {
            for name in material_entries(&spec).unwrap_or_default() {
                checked += 1;
                if !known.contains(name) {
                    unknown.push(format!("{label}:{line}: `{name}` is no Material icon ({taker})"));
                }
            }
        }
    }
    (checked, unknown)
}

/// The names of the Material icons azul registers.
fn material_names() -> BTreeSet<&'static str> {
    material_icons::ALL_ICONS
        .iter()
        .map(material_icons::icon_to_html_name)
        .collect()
}

/// The code of every source file under `dir` that is not a test, each with `label/` and its
/// path under `dir` as its label.
fn sources_under(dir: &Path, label: &str) -> Vec<(String, String)> {
    let mut files = Vec::new();
    rust_files(dir, &mut files);
    files.sort();
    files
        .iter()
        .filter_map(|file| {
            let text = fs::read_to_string(file).ok()?;
            let inside = file.strip_prefix(dir).unwrap_or(file);
            Some((format!("{label}/{}", inside.display()), code_of(&text)))
        })
        .collect()
}

/// The libraries that this sweep does not read. It read the folders of `examples/` that began with `azul-`; these were `azlin-*` folders
/// (or were never in `examples/`). The move does not add them to the sweep. `sim`, for one, has a function `row` that is no icon call.
const NOT_SWEPT_LIBS: &[&str] = &[
    "azlin-secrets", "cbor", "chain", "cloud-kit", "compress", "content", "contract", "creds", "deliver",
    "drop", "drop-wasm", "enroll", "escalate-e1", "escalate-e2", "escalate-e34", "escalate-e56", "escrow",
    "groupkeys", "idtoken", "keys", "linkkit", "linkpass", "links", "merkle", "metrics", "policy", "preflate",
    "regbase", "reports", "requests", "room-wasm", "seams", "session", "sim", "spaces", "sync-node",
    "teamlog", "tlog", "webauthn",
];

#[test]
fn every_icon_an_app_asks_for_is_a_material_icon_azul_draws() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut apps = Vec::new();
    for (top, entry) in ["apps", "libs", "examples"].iter().flat_map(|top| fs::read_dir(examples.join("..").join(top)).into_iter().flatten().flatten().map(move |entry| (*top, entry))) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name != "icons-haiku" && !(top == "libs" && NOT_SWEPT_LIBS.contains(&name.as_str())) {
            // `apps:writer` and `examples:writer` are two crates: their private functions are not each other's
            apps.extend(sources_under(&entry.path().join("src"), &format!("{top}:{name}")));
        }
    }
    apps.sort();
    // The takers azul's own code defines: the widgets' `with_icon` and `Dom::create_icon`.
    let engine = examples.join("..");
    let mut callees = Callees::default();
    for (label, code) in apps.iter().chain(&sources_under(&engine.join("layout/src/widgets"), "widgets")) {
        callees.add(label, code);
    }
    let dom = fs::read_to_string(engine.join("core/src/dom.rs")).expect("core's dom.rs");
    callees.add("core/dom.rs", &code_of(&dom));

    let mut known = material_names();
    known.extend(crate::icons::KIT_SVG_ICONS.iter().map(|(name, _)| *name));
    let (checked, unknown) = unknown_icons(&apps, &callees, &known);
    println!("icon names checked: {checked}");
    assert!(checked > 500, "only {checked} icon names found: the sweep has gone blind");
    assert!(
        unknown.is_empty(),
        "azul's icon set has no such icon (a name from material_icons::ALL_ICONS draws): {unknown:#?}"
    );
}

/// The icon names `source` hands to something that takes one, by what `source` itself defines.
fn specs_in(source: &str) -> Vec<String> {
    let code = code_of(source);
    let mut callees = Callees::default();
    callees.add("source/lib.rs", &code);
    icon_literals(&code, &|name, qualified| callees.takers("source/lib.rs", name, qualified)).into_iter().map(|f| f.spec).collect()
}

/// What the sweep reports for `files` (a label and the text of each), when the icon set has the names in `known`.
fn sweep(files: &[(&str, &str)], known: &[&str]) -> Vec<String> {
    let coded: Vec<(String, String)> = files.iter().map(|(label, text)| (label.to_string(), code_of(text))).collect();
    let mut callees = Callees::default();
    for (label, code) in &coded {
        callees.add(label, code);
    }
    let known: BTreeSet<&str> = known.iter().copied().collect();
    unknown_icons(&coded, &callees, &known).1
}

#[test]
fn an_argument_for_an_icon_parameter_is_an_icon_name() {
    let source = r#"
        fn icon_button(app: &RefAny, icon: &str, name: &str) -> Dom { todo!() }
        fn labelled(&self, text: &str, glyph: AzString) -> Dom { todo!() }
        let small = |icon: &str, label: &str| { todo!() };
        fn create_icon<S: Into<AzString>>(icon_name: S) -> Self { todo!() }
        fn lay_out() {
            icon_button(app, "mail", "Mail");
            row.labelled("Open", "folder".into());
            small("settings", "Settings");
            Dom::create_icon("inbox".into());
            icon_button(app, "mail_outline", "not a name");
        }
    "#;
    assert_eq!(
        specs_in(source),
        ["mail", "folder", "settings", "inbox", "mail_outline"],
        "each name, and not the label beside it"
    );
}

#[test]
fn a_field_a_variable_and_a_function_result_are_icon_names_too() {
    let source = r#"
        struct Entry { icon: &'static str, label: &'static str }
        const ENTRIES: [Entry; 1] = [Entry { icon: "bookmark", label: "Marks" }];
        fn lay_out(on: bool) {
            let play_icon = if on { "pause" } else { "play_arrow" };
            let glyph: &str = "star";
            let same = icon == "not_taken";
        }
        fn icon_for(extension: &str) -> &'static str {
            match extension {
                "rs" | "py" => "code",
                "zip" => "folder_zip",
                _ => "description",
            }
        }
        fn icon_button(app: &RefAny) -> Dom { todo!() }
    "#;
    assert_eq!(
        specs_in(source),
        ["bookmark", "pause", "play_arrow", "star", "code", "folder_zip", "description"],
        "the values: not a pattern (`rs`), not a comparison (`not_taken`), not a Dom function"
    );
}

#[test]
fn a_comment_a_test_and_a_string_that_looks_like_code_are_no_icon_names() {
    let source = r##"
        fn icon_button(app: &RefAny, icon: &str) -> Dom { todo!() }
        fn lay_out() {
            // icon_button(app, "in_a_comment");
            /* icon_button(app, "in_a_block_comment"); */
            let quote = '"';
            let css = r#"icon_button(app, "in_a_raw_string")"#;
            let text = "icon_button(app, \"in_a_string\")";
            icon_button(app, "real");
        }
        #[cfg(test)]
        mod tests {
            fn t() { icon_button(app, "in_the_tests"); }
        }
    "##;
    assert_eq!(specs_in(source), ["real"]);
}

#[test]
fn a_fallback_list_is_checked_by_its_material_entries() {
    assert_eq!(material_entries("mail"), Some(vec!["mail"]));
    assert_eq!(
        material_entries("system:arrow-right,chevron_right"),
        Some(vec!["chevron_right"]),
        "an entry with a pack is the pack's"
    );
    assert_eq!(material_entries("ios:open_menu, kde:three-lines, menu"), Some(vec!["menu"]));
    assert_eq!(material_entries("Open a file"), None, "a sentence is no icon");
    assert_eq!(material_entries("assets/logo.png"), None, "a path is no icon");
    assert_eq!(material_entries("azul-logo"), None, "an icon the app registers itself");
    assert_eq!(material_entries(""), None, "no icon at all");
}

#[test]
fn a_name_the_icon_set_lacks_is_reported_with_its_place() {
    let source = "fn icon_button(icon: &str) -> Dom { todo!() }\nfn lay_out() {\n    icon_button(\"mail\");\n    icon_button(\"envelope_open\");\n}\n";
    let code = code_of(source);
    let mut callees = Callees::default();
    callees.add("azul-test/lib.rs", &code);
    let known: BTreeSet<&str> = BTreeSet::from(["mail"]);
    let (checked, unknown) = unknown_icons(&[("azul-test/lib.rs".to_string(), code)], &callees, &known);
    assert_eq!(checked, 2);
    assert_eq!(
        unknown,
        ["azul-test/lib.rs:4: `envelope_open` is no Material icon (`icon_button`, argument 1)"]
    );
}

#[test]
fn a_call_means_the_function_its_file_defines_then_its_crate_then_a_public_one() {
    let files = [
        // the kit's public `button(app, icon, label)`: any crate reaches it
        ("kit/ribbon.rs", "pub fn button(app: &RefAny, icon: &str, label: &str) -> RibbonButton { todo!() }"),
        // a real offender: a name the icon set lacks, handed to the kit's `button`
        ("app/ui.rs", "fn lay_out() { button(app, \"mail\", \"Mail\"); button(app, \"no_such_icon\", \"Broken\"); }"),
        // a `button` of its own whose third argument is a verb: the same name, no icon
        (
            "window/gui.rs",
            "fn lay_out() { let button = |label: &str, kind: Kind, verb: &'static str| todo!(); button(\"Accept\", Kind::Primary, \"accept\"); }",
        ),
        // a `switch` of its own, a function of a table of flags
        ("table/spec.rs", "const fn switch(long: &str, help: &str) -> Flag { todo!() }\nfn flags() { switch(\"json\", \"print\"); }"),
        // a `command` that takes no icon, called by its path from another crate
        ("agent/skill.rs", "pub fn command(program: &str, verb: &str) -> String { todo!() }"),
        ("window/follow.rs", "fn skill() { skill::command(\"azci\", verb); }"),
        // a closure takes an icon in its own file only: its real offender is reported, the same name in another file is not it
        ("maps/ui.rs", "fn lay_out() { let switch = |icon: &str, name: &str| todo!(); switch(\"nope_icon\", \"Name\"); }"),
        ("maps/other.rs", "fn lay_out() { switch(\"inbox\", \"Name\"); }"),
        // a private function takes an icon in its own crate only
        ("other/a.rs", "fn command(icon: &str, label: &str) -> Item { todo!() }"),
        ("other/b.rs", "fn lay_out() { command(\"gone_icon\", \"Label\"); }"),
    ];
    assert_eq!(
        sweep(&files, &["mail"]),
        [
            "app/ui.rs:1: `no_such_icon` is no Material icon (`button`, argument 2)",
            "maps/ui.rs:1: `nope_icon` is no Material icon (`switch`, argument 1)",
            "other/b.rs:1: `gone_icon` is no Material icon (`command`, argument 1)",
        ],
        "the three real offenders, and not `accept`, `json`, `azci` or `inbox`"
    );
}

#[test]
fn a_call_by_path_reaches_the_function_of_that_path_even_where_the_file_has_a_name_of_its_own() {
    let files = [
        ("kit/ribbon.rs", "pub fn button(app: &RefAny, icon: &str, label: &str) -> RibbonButton { todo!() }"),
        // the file's own `button` takes no icon; the call by path is the kit's
        (
            "app/ui.rs",
            "fn button(label: &str, kind: Kind) -> Item { todo!() }\nfn lay_out() { button(\"Accept\", Kind::Primary); ribbon::button(app, \"bad_name\", \"Label\"); }",
        ),
    ];
    assert_eq!(
        sweep(&files, &[]),
        ["app/ui.rs:2: `bad_name` is no Material icon (`button`, argument 2)"],
        "the kit's call is checked, the file's own call is not read as the kit's"
    );
}

#[test]
fn a_file_that_brings_in_a_whole_module_may_call_any_function_of_it() {
    let files = [
        ("kit/ribbon.rs", "pub fn big_button(app: &RefAny, icon: &str, label: &str) -> RibbonButton { todo!() }\npub fn small_button(app: &RefAny, icon: &str) -> RibbonButton { todo!() }"),
        // the glob names no function: the file defines a `big_button` of its own that takes no icon, and the glob may bring in the kit's
        (
            "app/ui.rs",
            "use azul_appkit::ribbon::*;\nfn big_button(label: &str) -> Item { todo!() }\nfn lay_out() { big_button(app, \"gone_icon\", \"Label\"); }",
        ),
        // `super::*` is the file's own neighbours: not a module of another crate
        (
            "app/own.rs",
            "use super::*;\nfn small_button(label: &str) -> Item { todo!() }\nfn lay_out() { small_button(\"verb\"); }",
        ),
    ];
    assert_eq!(
        sweep(&files, &[]),
        ["app/ui.rs:3: `gone_icon` is no Material icon (`big_button`, argument 2)"],
        "a call that the glob may have brought in is checked, and where there is no glob the file's own name is not the kit's"
    );
}

#[test]
fn two_crates_of_the_same_name_in_different_folders_do_not_share_their_private_functions() {
    // the labels of the real sweep carry the folder: `apps:writer` and `examples:writer`
    let files = [
        ("apps:writer/a.rs", "fn command(icon: &str, label: &str) -> Item { todo!() }"),
        ("apps:writer/b.rs", "fn lay_out() { command(\"gone_icon\", \"Label\"); }"),
        ("examples:writer/c.rs", "fn lay_out() { command(\"verb\", \"Label\"); }"),
    ];
    assert_eq!(
        sweep(&files, &[]),
        ["apps:writer/b.rs:1: `gone_icon` is no Material icon (`command`, argument 1)"],
        "the private `command` of one crate is not reached from the other"
    );
}

#[test]
fn a_public_method_is_called_from_every_crate_and_a_private_one_from_its_own() {
    let files = [
        (
            "widgets/chip.rs",
            "impl Chip { pub fn with_icon(mut self, icon: AzString) -> Self { todo!() } fn set_glyph(&mut self, glyph: &str) { todo!() } }",
        ),
        ("app/ui.rs", "fn lay_out() { Chip::create(\"x\").with_icon(\"bad_one\".into()); chip.set_glyph(\"not_reached\"); }"),
        ("widgets/own.rs", "fn lay_out() { chip.set_glyph(\"bad_two\"); }"),
    ];
    assert_eq!(
        sweep(&files, &[]),
        [
            "app/ui.rs:1: `bad_one` is no Material icon (`with_icon`, argument 1)",
            "widgets/own.rs:1: `bad_two` is no Material icon (`set_glyph`, argument 1)",
        ]
    );
}

#[test]
fn the_names_azul_registers_are_the_material_icons() {
    let known = material_names();
    for name in ["inbox", "folder", "add", "pie_chart", "format_bold", "chevron_right"] {
        assert!(known.contains(name), "`{name}` is a Material icon");
    }
    for name in ["plus", "pies", "envelope_open", "Folder_mail"] {
        assert!(!known.contains(name), "`{name}` is not");
    }
}

#[test]
fn the_kit_draws_only_names_the_material_font_lacks() {
    let material = material_names();
    for (name, _) in crate::icons::KIT_SVG_ICONS {
        assert!(!material.contains(name), "`{name}` is a Material icon: the kit's would shadow it");
    }
    assert!(
        crate::icons::KIT_SVG_ICONS.iter().any(|(name, _)| *name == "function"),
        "fx is the kit's `function`: the classic Material font has only the sigma, `functions`"
    );
    assert!(material.contains("functions"));
}

/// An icon of the kit is a Material-style document: the 24 unit grid, painted in
/// `currentColor` only, so that it takes the ink of its node as a glyph does.
#[test]
fn a_kit_icon_is_a_24_unit_svg_in_current_color_alone() {
    for (name, svg) in crate::icons::KIT_SVG_ICONS {
        assert!(svg.contains("viewBox=\"0 0 24 24\""), "`{name}`: the 24 unit grid");
        assert!(svg.contains("stroke=\"currentColor\""), "`{name}`: painted in currentColor");
        assert!(svg.contains("fill=\"none\""), "`{name}`: a stroke, no fill");
        assert!(!svg.contains('#'), "`{name}`: no colour of its own");
        assert!(svg.contains("stroke-width=\"2\""), "`{name}`: the 2 unit stroke of the Material icons");
    }
}
