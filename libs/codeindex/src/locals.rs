//! The names a function binds, found by a token scan: parameters, `let`, `for`, closures, match
//! arms (Rust); parameters, receivers, `:=`, `var`, `range` (Go). No scopes: a binding is seen from
//! its token to the end of the function, and the nearest one before the cursor wins. The type of a
//! binding is a base name when the code says it in one token run (`x: &Foo`, `Foo { .. }`,
//! `Foo::new(..)`, `x T`, `&T{`), never inferred.

use crate::model::Lang;
use crate::tok::{Tok, T};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Local {
    pub name: String,
    /// The token of the name: byte range and 0-based line and byte column.
    pub start: u32,
    pub end: u32,
    pub line: u32,
    pub col: u32,
    /// The base name of the declared type (`Foo` for `&mut Foo<T>`), or empty.
    pub ty: String,
    /// `Foo` for `let x = Foo::new(..)`: a type and the associated function whose result decides.
    pub init: Option<(String, String)>,
    /// A parameter or the receiver.
    pub param: bool,
}

fn text<'a>(src: &'a [u8], t: &Tok) -> &'a str {
    std::str::from_utf8(&src[t.start as usize..t.end as usize]).unwrap_or("")
}

fn is_upper(s: &str) -> bool {
    s.as_bytes().first().map(|b| b.is_ascii_uppercase()).unwrap_or(false)
}

static WRAPPERS: [&str; 9] = ["Box", "Rc", "Arc", "RefCell", "Cell", "Mutex", "RwLock", "Cow", "Pin"];
static RUST_KW: [&str; 12] = ["mut", "ref", "box", "dyn", "impl", "as", "in", "if", "let", "self", "Self", "crate"];

/// The base name of the type that starts at token `i` (up to `stop`): references, `mut`, lifetimes
/// and the wrappers are skipped, a path gives its last segment. Empty when nothing is said.
pub fn rust_type_base(src: &[u8], toks: &[Tok], mut i: usize, stop: usize) -> String {
    let mut guard = 0;
    while i < stop && guard < 64 {
        guard += 1;
        let t = &toks[i];
        match t.kind {
            T::Punct if t.ch == b'&' || t.ch == b'*' => i += 1,
            T::Lifetime => i += 1,
            T::Ident => {
                let s = text(src, t);
                if s == "mut" || s == "const" || s == "dyn" || s == "impl" {
                    i += 1;
                    continue;
                }
                // a path: a::b::C
                let mut last = i;
                let mut k = i;
                while k + 2 < stop + 1 && k + 1 < toks.len() && toks[k + 1].kind == T::PathSep && k + 2 < toks.len() && toks[k + 2].kind == T::Ident {
                    k += 2;
                    last = k;
                    if k >= stop {
                        break;
                    }
                }
                let name = text(src, &toks[last]);
                if WRAPPERS.contains(&name) && last + 1 < stop && toks[last + 1].kind == T::Punct && toks[last + 1].ch == b'<' {
                    i = last + 2;
                    continue;
                }
                return name.to_string();
            }
            _ => return String::new(),
        }
    }
    String::new()
}

/// Go: `*T`, `[]T`, `...T`, `pkg.T` give `T`.
pub fn go_type_base(src: &[u8], toks: &[Tok], mut i: usize, stop: usize) -> String {
    let mut guard = 0;
    while i < stop && guard < 64 {
        guard += 1;
        let t = &toks[i];
        match t.kind {
            T::Punct if t.ch == b'*' || t.ch == b'&' => i += 1,
            T::DotDot => i += 1,
            T::Punct if t.ch == b'[' => {
                // []T or [N]T
                let mut k = i + 1;
                while k < stop && !(toks[k].kind == T::Punct && toks[k].ch == b']') {
                    k += 1;
                }
                i = k + 1;
            }
            T::Ident => {
                let s = text(src, t);
                if s == "map" || s == "chan" || s == "func" || s == "struct" || s == "interface" {
                    return String::new();
                }
                let mut last = i;
                if i + 2 < toks.len() && toks[i + 1].kind == T::Punct && toks[i + 1].ch == b'.' && toks[i + 2].kind == T::Ident && i + 2 < stop {
                    last = i + 2;
                }
                return text(src, &toks[last]).to_string();
            }
            _ => return String::new(),
        }
    }
    String::new()
}

fn mk(src: &[u8], t: &Tok, ty: String, init: Option<(String, String)>, param: bool) -> Local {
    Local { name: text(src, t).to_string(), start: t.start, end: t.end, line: t.line, col: t.col as u32, ty, init, param }
}

fn open_close(ch: u8) -> (bool, bool) {
    (ch == b'(' || ch == b'[' || ch == b'{', ch == b')' || ch == b']' || ch == b'}')
}

/// The index of the token that closes the group opened at `i`, or `stop` when it does not.
fn close_of(toks: &[Tok], i: usize, stop: usize) -> usize {
    let mut depth = 0i32;
    let mut k = i;
    while k < stop {
        if toks[k].kind == T::Punct {
            let (o, c) = open_close(toks[k].ch);
            if o {
                depth += 1;
            } else if c {
                depth -= 1;
                if depth == 0 {
                    return k;
                }
            }
        }
        k += 1;
    }
    stop
}

/// The identifiers a pattern binds, in tokens `a..b`: lower-case identifiers that are not followed
/// by `(`, `{`, `::`, `!` or `:` (a struct pattern field), and not keywords.
fn pattern_names(src: &[u8], toks: &[Tok], a: usize, b: usize, out: &mut Vec<usize>) {
    let mut k = a;
    while k < b {
        let t = &toks[k];
        if t.kind == T::Ident {
            let s = text(src, t);
            let next = toks.get(k + 1).filter(|_| k + 1 < b + 1);
            let followed_by_path = next.map(|n| n.kind == T::PathSep || (n.kind == T::Punct && (n.ch == b'(' || n.ch == b'{' || n.ch == b'!'))).unwrap_or(false);
            let prev_path = k > a && toks[k - 1].kind == T::PathSep;
            let is_field_label = next.map(|n| n.kind == T::Punct && n.ch == b':').unwrap_or(false) && k + 1 < b;
            if !RUST_KW.contains(&s) && !is_upper(s) && !followed_by_path && !prev_path && !is_field_label && s != "_" {
                out.push(k);
            }
        }
        k += 1;
    }
}

/// The bindings of Rust tokens `a..b` (the function: signature and body). `self_ty` is the base
/// name of the self type of the enclosing impl, used for `self`.
pub fn rust_locals(src: &[u8], toks: &[Tok], a: usize, b: usize, self_ty: &str) -> Vec<Local> {
    let mut out: Vec<Local> = Vec::new();
    let mut i = a;
    // the parameters: the first '(' after `fn`
    let mut seen_fn = false;
    while i < b {
        let t = &toks[i];
        if t.kind == T::Ident && text(src, t) == "fn" {
            seen_fn = true;
        }
        if seen_fn && t.kind == T::Punct && t.ch == b'(' {
            let close = close_of(toks, i, b);
            let mut k = i + 1;
            let mut depth = 0i32;
            let mut start = k;
            while k <= close && k < b {
                let tk = &toks[k];
                let is_sep = tk.kind == T::Punct && tk.ch == b',' && depth == 0;
                if tk.kind == T::Punct {
                    let (o, c) = open_close(tk.ch);
                    if o || tk.ch == b'<' {
                        depth += 1;
                    } else if (c && k != close) || tk.ch == b'>' {
                        depth -= 1;
                    }
                }
                if is_sep || k == close {
                    param_of(src, toks, start, k, self_ty, &mut out);
                    start = k + 1;
                }
                k += 1;
            }
            i = close + 1;
            break;
        }
        i += 1;
    }
    // the body
    while i < b {
        let t = &toks[i];
        if t.kind == T::Ident {
            match text(src, t) {
                "let" => {
                    let mut k = i + 1;
                    let mut depth = 0i32;
                    let pat_start = k;
                    let mut colon: Option<usize> = None;
                    let mut eq: Option<usize> = None;
                    while k < b {
                        let tk = &toks[k];
                        if tk.kind == T::Punct {
                            let (o, c) = open_close(tk.ch);
                            if o {
                                depth += 1;
                            } else if c {
                                depth -= 1;
                                if depth < 0 {
                                    break;
                                }
                            } else if depth == 0 && tk.ch == b':' && colon.is_none() && eq.is_none() {
                                colon = Some(k);
                            } else if depth == 0 && tk.ch == b'=' && eq.is_none() {
                                eq = Some(k);
                                break;
                            } else if depth == 0 && tk.ch == b';' {
                                break;
                            }
                        }
                        k += 1;
                    }
                    let pat_end = colon.or(eq).unwrap_or(k);
                    let mut names = Vec::new();
                    pattern_names(src, toks, pat_start, pat_end, &mut names);
                    let ty = match colon {
                        Some(c) => rust_type_base(src, toks, c + 1, eq.unwrap_or(k).min(b)),
                        None => String::new(),
                    };
                    let init = match eq {
                        Some(e) => rust_init_hint(src, toks, e + 1, b),
                        None => None,
                    };
                    let simple = names.len() == 1 && (pat_end - pat_start <= 2);
                    for n in names {
                        let (ty2, init2) = if simple { (ty.clone(), init.clone()) } else { (String::new(), None) };
                        out.push(mk(src, &toks[n], ty2, init2, false));
                    }
                    i = eq.unwrap_or(k);
                    continue;
                }
                "for" => {
                    let mut k = i + 1;
                    let mut names = Vec::new();
                    while k < b && !(toks[k].kind == T::Ident && text(src, &toks[k]) == "in") && !(toks[k].kind == T::Punct && toks[k].ch == b'{') {
                        k += 1;
                    }
                    pattern_names(src, toks, i + 1, k, &mut names);
                    for n in names {
                        out.push(mk(src, &toks[n], String::new(), None, false));
                    }
                }
                _ => {}
            }
        } else if t.kind == T::Punct && t.ch == b'|' {
            // a closure `|a, b: T|` when the `|` starts an expression
            let prev_ok = i == 0 || {
                let p = &toks[i - 1];
                (p.kind == T::Punct && matches!(p.ch, b'(' | b',' | b'=' | b'{' | b';' | b'&' | b'!' | b'[' | b':' | b'|')) || p.kind == T::FatArrow || p.kind == T::Arrow || (p.kind == T::Ident && text(src, p) == "move")
            };
            if prev_ok && !(i + 1 < b && toks[i + 1].kind == T::Punct && toks[i + 1].ch == b'|' && i > 0 && toks[i - 1].kind == T::Punct && toks[i - 1].ch == b'|') {
                let mut k = i + 1;
                let mut depth = 0i32;
                while k < b {
                    let tk = &toks[k];
                    if tk.kind == T::Punct {
                        let (o, c) = open_close(tk.ch);
                        if o || tk.ch == b'<' {
                            depth += 1;
                        } else if c || tk.ch == b'>' {
                            depth -= 1;
                        } else if tk.ch == b'|' && depth <= 0 {
                            break;
                        }
                    }
                    if tk.line > t.line + 4 {
                        break;
                    }
                    k += 1;
                }
                if k < b && toks[k].kind == T::Punct && toks[k].ch == b'|' {
                    // split on commas at depth 0
                    let mut s = i + 1;
                    let mut d = 0i32;
                    let mut j = i + 1;
                    while j <= k {
                        let tj = &toks[j];
                        let sep = tj.kind == T::Punct && tj.ch == b',' && d == 0;
                        if tj.kind == T::Punct {
                            let (o, c) = open_close(tj.ch);
                            if o || tj.ch == b'<' {
                                d += 1;
                            } else if (c) || tj.ch == b'>' {
                                d -= 1;
                            }
                        }
                        if sep || j == k {
                            param_of(src, toks, s, j, self_ty, &mut out);
                            s = j + 1;
                        }
                        j += 1;
                    }
                    i = k;
                }
            }
        } else if t.kind == T::FatArrow {
            // a match arm: the pattern is back to the previous `,`, `{`, `}` or `=>` at the same depth
            let mut k = i;
            let mut depth = 0i32;
            while k > a {
                k -= 1;
                let tk = &toks[k];
                if tk.kind == T::Punct {
                    let (o, c) = open_close(tk.ch);
                    if c {
                        depth += 1;
                    } else if o {
                        if depth == 0 {
                            break;
                        }
                        depth -= 1;
                    } else if tk.ch == b',' && depth == 0 {
                        break;
                    }
                }
                if tk.kind == T::FatArrow && depth == 0 {
                    break;
                }
                if t.line > tk.line + 6 {
                    break;
                }
            }
            let mut names = Vec::new();
            pattern_names(src, toks, k + 1, i, &mut names);
            // an `if` guard is not a pattern
            let guard = (k + 1..i).find(|j| toks[*j].kind == T::Ident && text(src, &toks[*j]) == "if").unwrap_or(i);
            for n in names.into_iter().filter(|n| *n < guard) {
                out.push(mk(src, &toks[n], String::new(), None, false));
            }
        }
        // `if let PAT =` and `while let PAT =` are covered by the `let` branch
        i += 1;
    }
    out
}

fn param_of(src: &[u8], toks: &[Tok], a: usize, b: usize, self_ty: &str, out: &mut Vec<Local>) {
    if a >= b || a >= toks.len() {
        return;
    }
    // `self`, `&self`, `&mut self`, `mut self`
    if let Some(k) = (a..b.min(a + 5)).find(|k| toks[*k].kind == T::Ident && text(src, &toks[*k]) == "self") {
        let only_prefix = (a..k).all(|j| (toks[j].kind == T::Punct && toks[j].ch == b'&') || toks[j].kind == T::Lifetime || (toks[j].kind == T::Ident && text(src, &toks[j]) == "mut"));
        if only_prefix {
            out.push(mk(src, &toks[k], self_ty.to_string(), None, true));
            return;
        }
    }
    // pattern ':' type
    let mut colon = None;
    let mut depth = 0i32;
    for (k, tk) in toks.iter().enumerate().take(b).skip(a) {
        if tk.kind == T::Punct {
            let (o, c) = open_close(tk.ch);
            if o {
                depth += 1;
            } else if c {
                depth -= 1;
            } else if tk.ch == b':' && depth == 0 {
                colon = Some(k);
                break;
            }
        }
    }
    let pat_end = colon.unwrap_or(b);
    let mut names = Vec::new();
    pattern_names(src, toks, a, pat_end, &mut names);
    let ty = colon.map(|c| rust_type_base(src, toks, c + 1, b)).unwrap_or_default();
    let simple = names.len() == 1 && pat_end - a <= 2;
    for n in names {
        out.push(mk(src, &toks[n], if simple { ty.clone() } else { String::new() }, None, true));
    }
}

/// `Foo { .. }` gives type `Foo`; `Foo::make(..)` gives (`Foo`, `make`); `&Foo{..}` likewise.
fn rust_init_hint(src: &[u8], toks: &[Tok], mut i: usize, b: usize) -> Option<(String, String)> {
    while i < b && toks[i].kind == T::Punct && (toks[i].ch == b'&') {
        i += 1;
    }
    if i < b && toks[i].kind == T::Ident && text(src, &toks[i]) == "mut" {
        i += 1;
    }
    // a::b::Foo ...
    let mut k = i;
    let mut segs: Vec<usize> = Vec::new();
    while k < b && toks[k].kind == T::Ident {
        segs.push(k);
        if k + 2 < b + 1 && k + 1 < toks.len() && toks[k + 1].kind == T::PathSep && k + 2 < toks.len() && toks[k + 2].kind == T::Ident {
            k += 2;
        } else {
            break;
        }
    }
    if segs.is_empty() {
        return None;
    }
    let last = *segs.last()?;
    let next = toks.get(last + 1)?;
    let last_text = text(src, &toks[last]);
    if is_upper(last_text) && next.kind == T::Punct && next.ch == b'{' {
        return Some((last_text.to_string(), String::new()));
    }
    if segs.len() >= 2 && next.kind == T::Punct && next.ch == b'(' {
        let ty = text(src, &toks[segs[segs.len() - 2]]);
        if is_upper(ty) {
            return Some((ty.to_string(), last_text.to_string()));
        }
    }
    None
}

/// The bindings of Go tokens `a..b` (the function: receiver, signature and body).
pub fn go_locals(src: &[u8], toks: &[Tok], a: usize, b: usize) -> Vec<Local> {
    let mut out: Vec<Local> = Vec::new();
    let mut i = a;
    // `func (r *T) Name(params) results {`: each `(` group before the body `{` lists parameters
    if i < b && toks[i].kind == T::Ident && text(src, &toks[i]) == "func" {
        let mut k = i + 1;
        while k < b && !(toks[k].kind == T::Punct && toks[k].ch == b'{') {
            if toks[k].kind == T::Punct && toks[k].ch == b'(' {
                let close = close_of(toks, k, b);
                go_params(src, toks, k + 1, close, &mut out);
                k = close;
            }
            k += 1;
        }
        i = k;
    }
    while i < b {
        let t = &toks[i];
        if t.kind == T::Define {
            // names back to the start of the statement: a, b :=
            let mut names: Vec<usize> = Vec::new();
            let mut k = i;
            while k > a {
                k -= 1;
                let tk = &toks[k];
                match tk.kind {
                    T::Ident => {
                        let s = text(src, tk);
                        if matches!(s, "if" | "for" | "switch" | "case" | "else" | "range" | "go" | "defer" | "return") {
                            break;
                        }
                        names.push(k);
                    }
                    T::Punct if tk.ch == b',' => {}
                    _ => break,
                }
            }
            names.reverse();
            let init = go_init_type(src, toks, i + 1, b);
            let hint = if init.is_empty() { go_call_hint(src, toks, i + 1, b) } else { None };
            let single = names.len() == 1;
            for n in names {
                if text(src, &toks[n]) == "_" {
                    continue;
                }
                out.push(mk(src, &toks[n], if single { init.clone() } else { String::new() }, if single { hint.clone() } else { None }, false));
            }
        } else if t.kind == T::Ident {
            match text(src, t) {
                "var" => {
                    // var a, b T  /  var a = ...  (a block `var (` is read per line)
                    let mut k = i + 1;
                    let block = k < b && toks[k].kind == T::Punct && toks[k].ch == b'(';
                    let end = if block { close_of(toks, k, b) } else { b };
                    if block {
                        k += 1;
                    }
                    let mut line_start = k;
                    while line_start < end {
                        let line = toks[line_start].line;
                        let mut e = line_start;
                        while e < end && toks[e].line == line {
                            e += 1;
                        }
                        var_spec(src, toks, line_start, e, &mut out);
                        line_start = e;
                        if !block {
                            break;
                        }
                    }
                }
                "range" => {}
                _ => {}
            }
        }
        i += 1;
    }
    out
}

fn var_spec(src: &[u8], toks: &[Tok], a: usize, b: usize, out: &mut Vec<Local>) {
    let mut names = Vec::new();
    let mut k = a;
    while k < b && toks[k].kind == T::Ident {
        names.push(k);
        if k + 1 < b && toks[k + 1].kind == T::Punct && toks[k + 1].ch == b',' {
            k += 2;
        } else {
            k += 1;
            break;
        }
    }
    let ty = if k < b && !(toks[k].kind == T::Punct && toks[k].ch == b'=') { go_type_base(src, toks, k, b) } else { String::new() };
    let eq = (0..b - a).find(|d| toks[a + d].kind == T::Punct && toks[a + d].ch == b'=').map(|d| a + d + 1);
    let ty = if ty.is_empty() {
        match eq {
            Some(e) => go_init_type(src, toks, e, b),
            None => ty,
        }
    } else {
        ty
    };
    let hint = if ty.is_empty() { eq.and_then(|e| go_call_hint(src, toks, e, b)) } else { None };
    let single = names.len() == 1;
    for n in names {
        if text(src, &toks[n]) != "_" {
            out.push(mk(src, &toks[n], if single { ty.clone() } else { String::new() }, if single { hint.clone() } else { None }, false));
        }
    }
}

/// The type a Go initialiser says: `T{`, `&T{`, `pkg.T{`, `NewT(`, `new(T)`.
fn go_init_type(src: &[u8], toks: &[Tok], mut i: usize, b: usize) -> String {
    while i < b && toks[i].kind == T::Punct && (toks[i].ch == b'&' || toks[i].ch == b'*') {
        i += 1;
    }
    if i >= b || toks[i].kind != T::Ident {
        return String::new();
    }
    let mut last = i;
    if i + 2 < b && toks[i + 1].kind == T::Punct && toks[i + 1].ch == b'.' && toks[i + 2].kind == T::Ident {
        last = i + 2;
    }
    let name = text(src, &toks[last]);
    if let Some(n) = toks.get(last + 1) {
        if n.kind == T::Punct && n.ch == b'{' && !name.is_empty() {
            return name.to_string();
        }
        if n.kind == T::Punct && n.ch == b'(' {
            if name == "new" && last + 2 < b && toks[last + 2].kind == T::Ident {
                return text(src, &toks[last + 2]).to_string();
            }
            if let Some(r) = name.strip_prefix("New") {
                if !r.is_empty() {
                    return r.to_string();
                }
            }
        }
    }
    String::new()
}

/// `pkg.Func(..)` gives (`pkg`, `Func`), `Func(..)` gives (``, `Func`): the call whose result types the binding.
fn go_call_hint(src: &[u8], toks: &[Tok], mut i: usize, b: usize) -> Option<(String, String)> {
    while i < b && toks[i].kind == T::Punct && (toks[i].ch == b'&' || toks[i].ch == b'*') {
        i += 1;
    }
    if i >= b || toks[i].kind != T::Ident {
        return None;
    }
    if i + 3 < b && toks[i + 1].kind == T::Punct && toks[i + 1].ch == b'.' && toks[i + 2].kind == T::Ident && toks[i + 3].kind == T::Punct && toks[i + 3].ch == b'(' {
        return Some((text(src, &toks[i]).to_string(), text(src, &toks[i + 2]).to_string()));
    }
    if i + 1 < b && toks[i + 1].kind == T::Punct && toks[i + 1].ch == b'(' {
        return Some((String::new(), text(src, &toks[i]).to_string()));
    }
    None
}

/// Go parameters in tokens `a..b` (inside the parentheses): `a, b int`, `x *T`, `ctx context.Context`.
fn go_params(src: &[u8], toks: &[Tok], a: usize, b: usize, out: &mut Vec<Local>) {
    // groups split by commas at depth 0; a group of one identifier takes the type of the next group with a type
    let mut groups: Vec<(usize, usize)> = Vec::new();
    let mut s = a;
    let mut depth = 0i32;
    for k in a..=b {
        let end = k == b;
        let tk = if end { None } else { toks.get(k) };
        if let Some(tk) = tk {
            if tk.kind == T::Punct {
                let (o, c) = open_close(tk.ch);
                if o {
                    depth += 1;
                } else if c {
                    depth -= 1;
                }
            }
        }
        let comma = tk.is_some_and(|t| t.kind == T::Punct && t.ch == b',') && depth == 0;
        if end || comma {
            if k > s {
                groups.push((s, k));
            }
            s = k + 1;
        }
    }
    // from the end: a group with a name and a type fixes the type of the bare names before it
    let mut pending_ty = String::new();
    for (ga, gb) in groups.into_iter().rev() {
        if toks[ga].kind == T::Ident && gb > ga + 1 {
            let ty = go_type_base(src, toks, ga + 1, gb);
            pending_ty = ty.clone();
            if text(src, &toks[ga]) != "_" {
                out.push(mk(src, &toks[ga], ty, None, true));
            }
        } else if toks[ga].kind == T::Ident && gb == ga + 1 {
            // either a bare name (type follows in a later group) or an unnamed parameter type
            if text(src, &toks[ga]) != "_" {
                out.push(mk(src, &toks[ga], pending_ty.clone(), None, true));
            }
        }
    }
    // the order of the list follows the source
    out.sort_by_key(|l| l.start);
}

pub fn locals_for(lang: Lang, src: &[u8], toks: &[Tok], a: usize, b: usize, self_ty: &str) -> Vec<Local> {
    match lang {
        Lang::Rust => rust_locals(src, toks, a, b, self_ty),
        Lang::Go => go_locals(src, toks, a, b),
    }
}

#[cfg(test)]
#[path = "locals_test.rs"]
mod tests;
