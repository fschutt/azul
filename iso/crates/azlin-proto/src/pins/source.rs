//! What a crate's shipped code says, for the pins that are read from the code (ARCH27 RF12): a
//! small Rust lexer (comments left out, string literals resolved), the `#[cfg(test)]` items left
//! out, the crate's module tree as the compiler walks it from its root, and the items (functions,
//! constants, methods with their type) with the tokens of each.
//!
//! It reads source text, it does not parse Rust: enough for "which string literals does the node's
//! code hold" and "which items does it name", not a compiler. Each user states what it relies on.

use std::path::{Path, PathBuf};

/// One token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tok {
    /// An identifier or keyword; also a number's text.
    Ident(String),
    /// A string literal's value (escapes resolved, a line continuation skipped as Rust does).
    Str(String),
    /// One punctuation character.
    Punct(char),
}

impl Tok {
    pub fn is_ident(&self, s: &str) -> bool {
        matches!(self, Tok::Ident(i) if i == s)
    }

    pub fn is_punct(&self, c: char) -> bool {
        matches!(self, Tok::Punct(p) if *p == c)
    }

    pub fn ident(&self) -> Option<&str> {
        match self {
            Tok::Ident(i) => Some(i),
            _ => None,
        }
    }
}

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The tokens of Rust source `src`; comments (doc comments too) are left out.
pub fn lex(src: &str) -> Vec<Tok> {
    let c: Vec<char> = src.chars().collect();
    let n = c.len();
    let at = |i: usize| c.get(i).copied().unwrap_or('\0');
    let mut out = Vec::new();
    let mut i = 0;
    while i < n {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
        } else if ch == '/' && at(i + 1) == '/' {
            while i < n && c[i] != '\n' {
                i += 1;
            }
        } else if ch == '/' && at(i + 1) == '*' {
            let mut depth = 1;
            i += 2;
            while i < n && depth > 0 {
                if c[i] == '/' && at(i + 1) == '*' {
                    depth += 1;
                    i += 2;
                } else if c[i] == '*' && at(i + 1) == '/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
        } else if let Some((value, next)) = raw_string(&c, i) {
            out.push(Tok::Str(value));
            i = next;
        } else if ch == '"' || (ch == 'b' && at(i + 1) == '"') {
            let (value, next) = string(&c, if ch == 'b' { i + 1 } else { i });
            out.push(Tok::Str(value));
            i = next;
        } else if ch == '\'' {
            if at(i + 1) == '\\' {
                // an escaped char literal: '\n', '\'', '\u{..}'
                i += 3;
                while i < n && c[i] != '\'' {
                    i += 1;
                }
                i += 1;
            } else if at(i + 2) == '\'' {
                i += 3;
            } else {
                // a lifetime or a label
                i += 1;
                while i < n && is_ident_char(c[i]) {
                    i += 1;
                }
            }
        } else if ch == 'r' && at(i + 1) == '#' && is_ident_start(at(i + 2)) {
            // a raw identifier
            let start = i + 2;
            i = start;
            while i < n && is_ident_char(c[i]) {
                i += 1;
            }
            out.push(Tok::Ident(c[start..i].iter().collect()));
        } else if is_ident_char(ch) {
            let start = i;
            while i < n && is_ident_char(c[i]) {
                i += 1;
            }
            out.push(Tok::Ident(c[start..i].iter().collect()));
        } else {
            out.push(Tok::Punct(ch));
            i += 1;
        }
    }
    out
}

/// A raw string at `i` (`r"…"`, `r#"…"#`, `br"…"`): its value and the index after it.
fn raw_string(c: &[char], i: usize) -> Option<(String, usize)> {
    let mut j = i;
    if c.get(j) == Some(&'b') {
        j += 1;
    }
    if c.get(j) != Some(&'r') {
        return None;
    }
    j += 1;
    let mut hashes = 0;
    while c.get(j) == Some(&'#') {
        hashes += 1;
        j += 1;
    }
    if c.get(j) != Some(&'"') {
        return None;
    }
    j += 1;
    let start = j;
    while j < c.len() {
        if c[j] == '"' && (1..=hashes).all(|k| c.get(j + k) == Some(&'#')) {
            return Some((c[start..j].iter().collect(), j + 1 + hashes));
        }
        j += 1;
    }
    Some((c[start..].iter().collect(), c.len()))
}

/// A string literal whose opening quote is at `i`: its value and the index after it.
fn string(c: &[char], i: usize) -> (String, usize) {
    let mut s = String::new();
    let mut j = i + 1;
    while j < c.len() && c[j] != '"' {
        if c[j] == '\\' && j + 1 < c.len() {
            match c[j + 1] {
                '\n' | '\r' => {
                    // a line continuation: the line end and the next line's indentation go
                    j += 2;
                    while j < c.len() && c[j].is_whitespace() {
                        j += 1;
                    }
                    continue;
                }
                'n' => s.push('\n'),
                't' => s.push('\t'),
                'r' => s.push('\r'),
                '0' => s.push('\0'),
                '\\' => s.push('\\'),
                '"' => s.push('"'),
                '\'' => s.push('\''),
                other => {
                    s.push('\\');
                    s.push(other);
                }
            }
            j += 2;
        } else {
            s.push(c[j]);
            j += 1;
        }
    }
    (s, j + 1)
}

/// The index after the attribute `#[…]` (or `#![…]`) that starts at `i`, if one does.
fn attribute_end(t: &[Tok], i: usize) -> Option<usize> {
    if !t.get(i)?.is_punct('#') {
        return None;
    }
    let mut j = i + 1;
    if t.get(j)?.is_punct('!') {
        j += 1;
    }
    if !t.get(j)?.is_punct('[') {
        return None;
    }
    let mut depth = 0;
    while j < t.len() {
        if t[j].is_punct('[') {
            depth += 1;
        } else if t[j].is_punct(']') {
            depth -= 1;
            if depth == 0 {
                return Some(j + 1);
            }
        }
        j += 1;
    }
    Some(t.len())
}

/// Whether the attribute tokens `attr` (`#`, `[`, …, `]`) compile their item into tests only:
/// `cfg(test)`, or `cfg(all(…))` naming `test` without `not`. `cfg(any(test, …))` does not.
fn tests_only(attr: &[Tok]) -> bool {
    let body: Vec<&Tok> = attr
        .iter()
        .skip_while(|t| t.is_punct('#') || t.is_punct('!') || t.is_punct('['))
        .collect();
    if !body.first().is_some_and(|t| t.is_ident("cfg")) {
        return false;
    }
    let names = |s: &str| body.iter().any(|t| t.is_ident(s));
    let second = body.get(2).and_then(|t| t.ident());
    match second {
        Some("test") => body.get(3).is_some_and(|t| t.is_punct(')')),
        Some("all") => names("test") && !names("not"),
        _ => false,
    }
}

/// The index after the item that starts at `i`: its `;` or the `}` that closes its body, outside
/// any parentheses or brackets.
pub fn item_end(t: &[Tok], i: usize) -> usize {
    let (mut braces, mut other) = (0i32, 0i32);
    let mut j = i;
    while j < t.len() {
        match &t[j] {
            Tok::Punct('(') | Tok::Punct('[') => other += 1,
            Tok::Punct(')') | Tok::Punct(']') => other -= 1,
            Tok::Punct('{') => braces += 1,
            Tok::Punct('}') => {
                braces -= 1;
                if braces < 0 {
                    // the block around it closes (a field's or an arm's item): it ends before
                    return j;
                }
                if braces == 0 && other <= 0 {
                    return j + 1;
                }
            }
            Tok::Punct(';') if braces <= 0 && other <= 0 => return j + 1,
            _ => {}
        }
        j += 1;
    }
    t.len()
}

/// `t` without its `#[cfg(test)]` items (and with nothing at all for a file under `#![cfg(test)]`).
pub fn without_tests(t: &[Tok]) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < t.len() {
        if let Some(end) = attribute_end(t, i) {
            if tests_only(&t[i..end]) {
                if t.get(i + 1).is_some_and(|x| x.is_punct('!')) {
                    return Vec::new();
                }
                // the item's other attributes, then the item
                let mut j = end;
                while let Some(e) = attribute_end(t, j) {
                    j = e;
                }
                i = item_end(t, j);
                continue;
            }
        }
        out.push(t[i].clone());
        i += 1;
    }
    out
}

/// One file of a crate's module tree.
#[derive(Debug, Clone)]
pub struct Module {
    /// Its path in the crate (`["acme", "node"]`; empty: the root).
    pub path: Vec<String>,
    pub file: PathBuf,
    /// Its tokens without its `#[cfg(test)]` items.
    pub toks: Vec<Tok>,
}

/// The modules a build compiles from the crate root `root` (`src/lib.rs`, `src/main.rs`): every
/// `mod name;` that is not `#[cfg(test)]`, followed to its file (`#[path]` too), recursively;
/// inline `mod name { … }` stay in their file. Platform and feature cfgs count as compiled.
pub fn modules(root: &Path) -> Vec<Module> {
    let mut out = Vec::new();
    walk(root, Vec::new(), true, &mut out);
    out
}

fn walk(file: &Path, path: Vec<String>, owns_dir: bool, out: &mut Vec<Module>) {
    let Ok(src) = std::fs::read_to_string(file) else {
        panic!("{} cannot be read", file.display());
    };
    let toks = without_tests(&lex(&src));
    let dir = file.parent().map(Path::to_path_buf).unwrap_or_default();
    // where `mod name;` looks: beside a mod.rs / lib.rs / main.rs, else in the file's own directory
    let children_dir = if owns_dir {
        dir.clone()
    } else {
        dir.join(
            file.file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default(),
        )
    };
    let mut decls = Vec::new();
    let mut i = 0;
    let mut path_attr: Option<String> = None;
    // only declarations at the file's own level: braces of inline items are skipped
    let mut depth = 0i32;
    while i < toks.len() {
        if depth == 0 {
            if let Some(end) = attribute_end(&toks, i) {
                let a = &toks[i..end];
                if a.get(2).is_some_and(|t| t.is_ident("path")) {
                    path_attr = a.iter().find_map(|t| match t {
                        Tok::Str(s) => Some(s.clone()),
                        _ => None,
                    });
                }
                i = end;
                continue;
            }
            if toks[i].is_ident("mod") {
                if let (Some(Tok::Ident(name)), Some(after)) = (toks.get(i + 1), toks.get(i + 2)) {
                    if after.is_punct(';') {
                        decls.push((name.clone(), path_attr.take()));
                        i += 3;
                        continue;
                    }
                }
            }
            if toks[i].is_punct(';') {
                path_attr = None;
            }
        }
        if toks[i].is_punct('{') {
            depth += 1;
            if depth == 1 {
                path_attr = None;
            }
        } else if toks[i].is_punct('}') {
            depth -= 1;
        }
        i += 1;
    }
    out.push(Module {
        path: path.clone(),
        file: file.to_path_buf(),
        toks,
    });
    for (name, attr) in decls {
        let mut child = path.clone();
        child.push(name.clone());
        match attr {
            Some(p) => {
                let f = dir.join(p);
                let owns = f.file_name().is_some_and(|n| n == "mod.rs");
                walk(&f, child, owns, out);
            }
            None => {
                let flat = children_dir.join(format!("{name}.rs"));
                if flat.exists() {
                    walk(&flat, child, false, out);
                } else {
                    walk(&children_dir.join(&name).join("mod.rs"), child, true, out);
                }
            }
        }
    }
}

/// A function, constant or static of a module, or a method (or associated constant) of a type.
#[derive(Debug, Clone)]
pub struct Item {
    /// The type of an `impl` block's item.
    pub owner: Option<String>,
    pub name: String,
    pub toks: Vec<Tok>,
}

impl Item {
    /// The string literals the item holds.
    pub fn strings(&self) -> impl Iterator<Item = &str> {
        self.toks.iter().filter_map(|t| match t {
            Tok::Str(s) => Some(s.as_str()),
            _ => None,
        })
    }
}

/// The items of a module's tokens: functions, constants and statics at its level (inline modules
/// included), and the functions and constants of its `impl` blocks with their type.
pub fn items(t: &[Tok]) -> Vec<Item> {
    let mut out = Vec::new();
    let mut i = 0;
    level(t, &mut i, None, false, &mut out);
    out
}

fn level(t: &[Tok], i: &mut usize, owner: Option<&str>, inside: bool, out: &mut Vec<Item>) {
    while *i < t.len() {
        let tok = &t[*i];
        if inside && tok.is_punct('}') {
            *i += 1;
            return;
        }
        if tok.is_ident("impl") {
            let open = (*i..t.len())
                .find(|&j| t[j].is_punct('{'))
                .unwrap_or(t.len());
            let ty = impl_type(&t[*i + 1..open]);
            *i = open + 1;
            level(t, i, ty.as_deref(), true, out);
            continue;
        }
        if tok.is_ident("mod") && t.get(*i + 2).is_some_and(|x| x.is_punct('{')) {
            *i += 3;
            level(t, i, None, true, out);
            continue;
        }
        let named = match tok {
            Tok::Ident(k) if k == "fn" || k == "const" || k == "static" => {
                let mut j = *i + 1;
                if t.get(j).is_some_and(|x| x.is_ident("mut")) {
                    j += 1;
                }
                match t.get(j) {
                    // `const fn`, `const unsafe fn`: the `fn` names it
                    Some(Tok::Ident(n)) if k != "fn" && (n == "fn" || n == "unsafe") => None,
                    Some(Tok::Ident(n)) => Some(n.clone()),
                    _ => None,
                }
            }
            _ => None,
        };
        if let Some(name) = named {
            let end = item_end(t, *i);
            out.push(Item {
                owner: owner.map(str::to_string),
                name,
                toks: t[*i..end].to_vec(),
            });
            *i = end;
            continue;
        }
        if tok.is_punct('{') {
            // a struct's, enum's or trait's body
            let mut depth = 0;
            while *i < t.len() {
                if t[*i].is_punct('{') {
                    depth += 1;
                } else if t[*i].is_punct('}') {
                    depth -= 1;
                    if depth == 0 {
                        *i += 1;
                        break;
                    }
                }
                *i += 1;
            }
            continue;
        }
        *i += 1;
    }
}

/// The type an `impl` header (the tokens between `impl` and `{`) is for: the one after `for`,
/// else the first path's last segment, generics left out.
fn impl_type(header: &[Tok]) -> Option<String> {
    let mut h = header;
    // `impl<…>`
    if h.first().is_some_and(|t| t.is_punct('<')) {
        let mut depth = 0;
        let mut k = 0;
        while k < h.len() {
            if h[k].is_punct('<') {
                depth += 1;
            } else if h[k].is_punct('>') {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            k += 1;
        }
        h = &h[(k + 1).min(h.len())..];
    }
    if let Some(f) = h.iter().position(|t| t.is_ident("for")) {
        h = &h[f + 1..];
    }
    let mut last = None;
    for t in h {
        match t {
            Tok::Ident(s) if s == "where" => break,
            Tok::Ident(s) if s != "dyn" && s != "crate" && s != "self" && s != "super" => {
                last = Some(s.clone())
            }
            Tok::Punct(':') | Tok::Punct('&') => {}
            _ => break,
        }
    }
    last
}

/// Whether `t` holds `a :: b` (two names joined by a path separator).
pub fn has_path(t: &[Tok], a: &str, b: &str) -> bool {
    t.windows(4)
        .any(|w| w[0].is_ident(a) && w[1].is_punct(':') && w[2].is_punct(':') && w[3].is_ident(b))
}

/// Whether `t` calls a method `name`: `. name (`.
pub fn calls_method(t: &[Tok], name: &str) -> bool {
    t.windows(3)
        .any(|w| w[0].is_punct('.') && w[1].is_ident(name) && w[2].is_punct('('))
}

/// The names each `use` declaration of `t` holds, by declaration (`use a::b::{c, d};` →
/// `[a, b, c, d]`).
pub fn uses(t: &[Tok]) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < t.len() {
        if t[i].is_ident("use") {
            let end = item_end(t, i);
            out.push(
                t[i + 1..end]
                    .iter()
                    .filter_map(|x| x.ident().map(str::to_string))
                    .collect(),
            );
            i = end;
        } else {
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strs(t: &[Tok]) -> Vec<String> {
        t.iter()
            .filter_map(|x| match x {
                Tok::Str(s) => Some(s.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_lexer_reads_strings_and_skips_comments_chars_and_lifetimes() {
        let src = r##"
            // "not a string"
            /* "nor this" /* nested */ */
            fn f<'a>(x: &'a str) -> char {
                let _ = "select a \
                         from b";
                let _ = r#"raw "quoted""#;
                let _ = b"bytes";
                let _ = "esc \"q\" \\ {x}";
                '{'
            }
        "##;
        let t = lex(src);
        assert_eq!(
            strs(&t),
            vec![
                "select a from b".to_string(),
                "raw \"quoted\"".to_string(),
                "bytes".to_string(),
                "esc \"q\" \\ {x}".to_string(),
            ]
        );
        // the char literal '{' is no brace: the function is one item
        let it = items(&t);
        assert_eq!(it.len(), 1);
        assert_eq!(it[0].name, "f");
    }

    #[test]
    fn test_items_are_left_out_and_any_test_is_not() {
        let src = r#"
            const A: &str = "a";
            #[cfg(test)]
            mod tests { const B: &str = "b"; }
            #[cfg(all(test, feature = "dev"))]
            #[allow(dead_code)]
            fn c() { let _ = "c"; }
            #[cfg(any(test, feature = "pins"))]
            pub mod pins;
            #[cfg(not(test))]
            const D: [u8; 2] = [0; 2];
            #[cfg(test)]
            const E: [u8; 2] = [0; 2];
            const F: &str = "f";
        "#;
        let t = without_tests(&lex(src));
        // "pins" is the kept attribute's feature name
        assert_eq!(
            strs(&t),
            vec!["a".to_string(), "pins".to_string(), "f".to_string()]
        );
        assert!(t.iter().any(|x| x.is_ident("pins")), "any(test, ..) stays");
        assert!(t.iter().any(|x| x.is_ident("D")), "not(test) stays");
        assert!(
            !t.iter().any(|x| x.is_ident("E")),
            "a const with a `;` in its type"
        );
        assert!(without_tests(&lex("#![cfg(test)]\nconst X: u8 = 1;")).is_empty());
    }

    #[test]
    fn items_know_their_impl_type() {
        let src = r#"
            pub struct S { a: u8 }
            impl<H: Clone> Client<H> where H: Copy {
                pub async fn query(&self) { let _ = "select 1 from t"; }
                const K: u8 = 1;
            }
            impl std::fmt::Display for Row { fn fmt(&self) {} }
            pub const fn c() -> u8 { 1 }
            static mut M: u8 = 0;
            mod inner { pub fn deep() {} }
        "#;
        let got: Vec<(Option<String>, String)> = items(&lex(src))
            .into_iter()
            .map(|i| (i.owner, i.name))
            .collect();
        let s = |x: &str| x.to_string();
        assert_eq!(
            got,
            vec![
                (Some(s("Client")), s("query")),
                (Some(s("Client")), s("K")),
                (Some(s("Row")), s("fmt")),
                (None, s("c")),
                (None, s("M")),
                (None, s("deep")),
            ]
        );
    }

    #[test]
    fn paths_methods_and_uses_are_found() {
        let t = lex("use azlin_proto::acme::node::{TlsRequest, x};\nfn f() { azlin_proto::image::read(c); req.upsert(); }");
        assert!(has_path(&t, "image", "read"));
        assert!(calls_method(&t, "upsert"));
        assert!(!calls_method(&t, "read"));
        assert_eq!(
            uses(&t),
            vec![vec!["azlin_proto", "acme", "node", "TlsRequest", "x"]
                .into_iter()
                .map(String::from)
                .collect::<Vec<_>>()]
        );
    }
}
