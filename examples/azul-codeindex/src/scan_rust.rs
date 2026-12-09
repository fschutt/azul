//! The Rust item scanner. It reads the tokens of `lex_rust`, follows brackets and finds the items:
//! `mod`, `fn`, `struct` with fields, `enum` with variants, `trait`, `impl`, `type`, `const`,
//! `static`, `union`, `macro_rules!`, `extern crate` and the leaves of `use` trees. It does not
//! parse expressions and it needs no complete file.
//!
//! Half-typed code: a group (`{`, `(`, `[`) that was never closed ends where a line starts, at the
//! column of the item that opened the group or left of it, with an item keyword (`fn`, `pub`,
//! `impl`, `struct`, `#[` ...). That is how a method that lost its closing brace does not swallow
//! the methods after it. The item is flagged `F_UNCLOSED`.

use crate::limits::Limits;
use crate::lex_rust::lex_rust;
use crate::model::*;
use crate::strings::NO_STR;
use crate::tok::*;

/// A scanner that keeps its token buffer between files (one per thread).
pub struct RustScanner {
    toks: Vec<Tok>,
}

impl Default for RustScanner {
    fn default() -> Self {
        RustScanner::new()
    }
}

impl RustScanner {
    pub fn new() -> RustScanner {
        RustScanner { toks: Vec::new() }
    }

    /// Scans the text of one Rust file.
    pub fn scan(&mut self, src: &[u8], lim: &Limits) -> FileScan {
        let info = lex_rust(src, lim, &mut self.toks);
        let mut p = P {
            src,
            t: &self.toks,
            n: self.toks.len(),
            out: FileScan::new(Lang::Rust),
            lim: *lim,
            depth: 0,
            in_body: false,
            test_ctx: false,
            base_col: 0,
            unclosed: false,
            item_cap_hit: false,
        };
        p.out.bytes = src.len().min(u32::MAX as usize) as u32;
        p.out.lines = info.lines;
        if info.long_lines > 0 {
            p.out.notes |= N_LONG_LINES;
        }
        if info.tokens_capped {
            p.out.notes |= N_TOKENS_CAPPED;
        }
        if info.unterminated {
            p.out.notes |= N_UNTERMINATED;
        }
        if std::str::from_utf8(src).is_err() {
            p.out.notes |= N_LOSSY_UTF8;
        }
        p.file_docs();
        p.items_until(0, false, NO_PARENT);
        p.out
    }
}

/// Scans one file with a fresh token buffer.
pub fn scan_rust(src: &[u8], lim: &Limits) -> FileScan {
    RustScanner::new().scan(src, lim)
}

struct Pre {
    doc_start: u32,
    doc_end: u32,
    flags: u16,
    derive: u32,
    path_attr: u32,
    /// The first token of the item including attributes and docs.
    first: usize,
}

struct P<'a> {
    src: &'a [u8],
    t: &'a [Tok],
    n: usize,
    out: FileScan,
    lim: Limits,
    depth: u32,
    in_body: bool,
    test_ctx: bool,
    base_col: u16,
    /// Set by `skip_group` and `body`: the last group ended without its closing bracket.
    unclosed: bool,
    item_cap_hit: bool,
}

const ITEM_KW: &[&[u8]] = &[
    b"fn", b"pub", b"impl", b"struct", b"enum", b"trait", b"mod", b"use", b"const", b"static", b"type", b"extern",
    b"unsafe", b"macro_rules",
];

impl<'a> P<'a> {
    #[inline(always)]
    fn text(&self, i: usize) -> &'a [u8] {
        let t = &self.t[i];
        &self.src[t.start as usize..t.end as usize]
    }

    #[inline(always)]
    fn kw(&self, i: usize, w: &[u8]) -> bool {
        i < self.n && self.t[i].kind == T::Ident && self.text(i) == w
    }

    #[inline(always)]
    fn p(&self, i: usize, c: u8) -> bool {
        i < self.n && self.t[i].kind == T::Punct && self.t[i].ch == c
    }

    #[inline(always)]
    fn is_open(&self, i: usize) -> bool {
        i < self.n && self.t[i].kind == T::Punct && matches!(self.t[i].ch, b'(' | b'[' | b'{')
    }

    #[inline(always)]
    fn first_on_line(&self, i: usize) -> bool {
        i == 0 || self.t[i - 1].line < self.t[i].line
    }

    /// Is token `i` the start of an item at a column that cannot be inside the group of the
    /// current item? The sign of a group that was never closed.
    fn recovery_point(&self, i: usize) -> bool {
        if i >= self.n {
            return false;
        }
        let t = &self.t[i];
        if t.col > self.base_col || !self.first_on_line(i) {
            return false;
        }
        match t.kind {
            T::Ident => {
                let w = self.text(i);
                ITEM_KW.iter().any(|k| *k == w)
            }
            T::Punct => t.ch == b'#' && self.p(i + 1, b'['),
            _ => false,
        }
    }

    fn id(&mut self, bytes: &[u8]) -> u32 {
        self.out.strings.intern(bytes)
    }

    /// The id of the name token (a raw identifier loses its `r#`).
    fn name_id(&mut self, i: usize) -> u32 {
        let t = self.t[i];
        let mut b = &self.src[t.start as usize..t.end as usize];
        if b.starts_with(b"r#") {
            b = &b[2..];
        }
        self.out.strings.intern(b)
    }

    // ---- groups ----

    /// `i` is an opening bracket. Returns the index after the matching closing bracket. A group
    /// that is not closed ends at a recovery point or at the end of the tokens; `self.unclosed` says so.
    fn skip_group(&mut self, i: usize) -> usize {
        let mut d = 0i32;
        let mut m = i;
        while m < self.n {
            let t = self.t[m];
            if t.col <= self.base_col && m > i && self.recovery_point(m) {
                self.unclosed = true;
                self.out.notes |= N_UNBALANCED;
                return m;
            }
            if t.kind == T::Punct {
                match t.ch {
                    b'(' | b'[' | b'{' => d += 1,
                    b')' | b']' | b'}' => {
                        d -= 1;
                        if d <= 0 {
                            self.unclosed = false;
                            return m + 1;
                        }
                    }
                    _ => {}
                }
            }
            m += 1;
        }
        self.unclosed = true;
        self.out.notes |= N_UNBALANCED;
        self.n
    }

    /// `i` is a `<`. Returns the index after the matching `>`, or the index where the generics
    /// were given up (a `;`, a `}`, a recovery point).
    fn skip_angle(&mut self, i: usize) -> usize {
        let mut d = 0i32;
        let mut m = i;
        while m < self.n {
            let t = self.t[m];
            match t.kind {
                T::Punct => match t.ch {
                    b'<' => d += 1,
                    b'>' => {
                        d -= 1;
                        if d <= 0 {
                            return m + 1;
                        }
                    }
                    b'(' | b'[' => {
                        m = self.skip_group(m);
                        continue;
                    }
                    b'{' => {
                        // a const generic argument `<{ N }>`, else the body of the item
                        let prev_ok = m > i && (self.p(m - 1, b'<') || self.p(m - 1, b',') || self.p(m - 1, b'='));
                        if !prev_ok {
                            return m;
                        }
                        m = self.skip_group(m);
                        continue;
                    }
                    b';' | b'}' => return m,
                    _ => {}
                },
                _ => {
                    if m > i && self.recovery_point(m) {
                        return m;
                    }
                }
            }
            m += 1;
        }
        self.n
    }

    // ---- attributes and docs ----

    fn file_docs(&mut self) {
        let mut i = 0;
        let mut s = 0u32;
        let mut e = 0u32;
        while i < self.n {
            let t = self.t[i];
            if t.kind == T::DocInner {
                if s == 0 && e == 0 {
                    s = t.start;
                }
                e = t.end;
                i += 1;
            } else if t.kind == T::Punct && t.ch == b'#' && self.p(i + 1, b'!') && self.p(i + 2, b'[') {
                i = self.skip_group(i + 2);
            } else {
                break;
            }
        }
        self.out.file_doc_start = s;
        self.out.file_doc_end = e;
    }

    /// Reads docs and attributes from `*i`. Leaves `*i` at the first token that is neither.
    fn pre(&mut self, i: &mut usize) -> Pre {
        let mut pre = Pre { doc_start: 0, doc_end: 0, flags: 0, derive: NO_STR, path_attr: NO_STR, first: *i };
        loop {
            if *i >= self.n {
                break;
            }
            let t = self.t[*i];
            match t.kind {
                T::DocOuter => {
                    if pre.doc_start == 0 && pre.doc_end == 0 {
                        pre.doc_start = t.start;
                    }
                    pre.doc_end = t.end;
                    *i += 1;
                }
                T::DocInner => {
                    *i += 1;
                }
                T::Punct if t.ch == b'#' => {
                    let mut k = *i + 1;
                    if self.p(k, b'!') {
                        k += 1;
                    }
                    if !self.p(k, b'[') {
                        break;
                    }
                    let after = self.skip_group(k);
                    self.attr(k, after, &mut pre);
                    *i = after;
                }
                _ => break,
            }
        }
        pre
    }

    /// The attribute whose `[` is at `open` and whose group ends before `after`.
    fn attr(&mut self, open: usize, after: usize, pre: &mut Pre) {
        let inner = open + 1;
        if inner >= self.n || self.t[inner].kind != T::Ident {
            return;
        }
        let end = after.saturating_sub(1).max(inner);
        let name = self.text(inner);
        match name {
            b"test" => pre.flags |= F_TEST_FN,
            b"deprecated" => pre.flags |= F_DEPRECATED,
            b"macro_export" => pre.flags |= F_MACRO_EXPORT,
            b"cfg" => {
                let mut has_test = false;
                let mut has_not = false;
                for k in inner + 1..end {
                    if self.t[k].kind == T::Ident {
                        let w = self.text(k);
                        if w == b"test" {
                            has_test = true;
                        } else if w == b"not" {
                            has_not = true;
                        }
                    }
                }
                if has_test && !has_not {
                    pre.flags |= F_CFG_TEST;
                }
            }
            b"path" => {
                // path = "x.rs"
                let k = inner + 2;
                if self.p(inner + 1, b'=') && k < self.n && self.t[k].kind == T::Str {
                    let raw = self.text(k);
                    let a = raw.iter().position(|b| *b == b'"');
                    let z = raw.iter().rposition(|b| *b == b'"');
                    if let (Some(a), Some(z)) = (a, z) {
                        if z > a {
                            let s = raw[a + 1..z].to_vec();
                            pre.path_attr = self.id(&s);
                            pre.flags |= F_PATH_ATTR;
                        }
                    }
                }
            }
            b"derive" => {
                let mut list: Vec<u8> = Vec::new();
                let mut k = inner + 1;
                while k < end {
                    if self.t[k].kind == T::Ident {
                        let nxt_is_sep = k + 1 >= end || self.p(k + 1, b',') || self.p(k + 1, b')');
                        if nxt_is_sep {
                            if !list.is_empty() {
                                list.push(b',');
                            }
                            list.extend_from_slice(self.text(k));
                        }
                    }
                    k += 1;
                }
                if !list.is_empty() {
                    let id = self.id(&list);
                    if pre.derive == NO_STR {
                        pre.derive = id;
                    } else {
                        let mut both = self.out.strings.get(pre.derive).to_vec();
                        both.push(b',');
                        both.extend_from_slice(&list);
                        pre.derive = self.id(&both);
                    }
                    pre.flags |= F_HAS_DERIVE;
                }
            }
            _ => {}
        }
    }

    // ---- items ----

    fn can_push(&mut self) -> bool {
        if self.out.items.len() >= self.lim.max_items_per_file as usize {
            self.out.notes |= N_ITEMS_CAPPED;
            self.item_cap_hit = true;
            return false;
        }
        true
    }

    /// Pushes an item whose first token is `first_tok` (the visibility or the keyword) and whose
    /// name token is `name_tok`. `end` and `sig_end` are set later by `finish`.
    fn push(&mut self, kind: Kind, pre: &Pre, vis: u8, flags: u16, name_tok: Option<usize>, first_tok: usize, parent: u32) -> Option<usize> {
        if !self.can_push() {
            return None;
        }
        let ft = self.t[first_tok.min(self.n - 1)];
        let mut fl = flags | (pre.flags & (F_TEST_FN | F_PATH_ATTR | F_HAS_DERIVE | F_MACRO_EXPORT | F_DEPRECATED));
        if pre.flags & F_CFG_TEST != 0 || self.test_ctx {
            fl |= F_CFG_TEST;
        }
        if self.in_body {
            fl |= F_IN_BODY;
        }
        let (name, name_start, name_len, name_col) = match name_tok {
            Some(k) if k < self.n => {
                let t = self.t[k];
                (self.name_id(k), t.start, (t.end - t.start).min(65535) as u16, t.col)
            }
            _ => (NO_STR, ft.start, 0, ft.col),
        };
        let item = Item {
            kind,
            vis,
            flags: fl,
            name_len,
            name_col,
            name,
            parent,
            start: ft.start,
            end: ft.end,
            name_start,
            sig_end: ft.end,
            line: ft.line,
            line_end: ft.line,
            doc_start: pre.doc_start,
            doc_end: pre.doc_end,
            extra: if pre.path_attr != NO_STR { pre.path_attr } else { NO_STR },
            extra2: pre.derive,
        };
        self.out.items.push(item);
        Some(self.out.items.len() - 1)
    }

    /// Sets the end of item `idx` to the end of token `last` (the last token of the item) and its
    /// signature end to the start of token `sig` (the token that begins the body or ends the item).
    fn finish(&mut self, idx: usize, last: usize, sig: usize) {
        let last = last.min(self.n.saturating_sub(1));
        let lt = self.t[last];
        let it = &mut self.out.items[idx];
        it.end = lt.end.max(it.end);
        it.line_end = lt.line.max(it.line);
        let sig_end = if sig < self.n { self.t[sig].start } else { lt.end };
        it.sig_end = sig_end.max(it.name_start).min(it.end);
    }

    fn vis(&mut self, i: &mut usize) -> u8 {
        if !self.kw(*i, b"pub") {
            return VIS_PRIVATE;
        }
        *i += 1;
        if self.p(*i, b'(') {
            let w = if *i + 1 < self.n { self.text(*i + 1) } else { &[][..] };
            let v = match w {
                b"crate" => VIS_CRATE,
                b"super" => VIS_SUPER,
                b"self" | b"in" => VIS_RESTRICTED,
                _ => return VIS_PUB,
            };
            // only a group whose first token is one of these words is a visibility
            *i = self.skip_group(*i);
            return v;
        }
        VIS_PUB
    }

    /// Scans items from token `j`. With `until_close` it stops after the `}` that closes the
    /// group (`self.unclosed` is false then) or at a recovery point or the end (`self.unclosed`
    /// is true). Without it, it runs to the end of the tokens. Returns the index after the group.
    fn items_until(&mut self, mut j: usize, until_close: bool, parent: u32) -> usize {
        if self.depth >= self.lim.max_depth {
            self.out.notes |= N_DEPTH_CAPPED;
            if until_close {
                // skip the rest of the group, one level at a time
                let mut d = 1i32;
                while j < self.n {
                    if self.t[j].kind == T::Punct {
                        match self.t[j].ch {
                            b'(' | b'[' | b'{' => d += 1,
                            b')' | b']' | b'}' => {
                                d -= 1;
                                if d == 0 {
                                    self.unclosed = false;
                                    return j + 1;
                                }
                            }
                            _ => {}
                        }
                    }
                    j += 1;
                }
                self.unclosed = true;
                return self.n;
            }
            return self.n;
        }
        self.depth += 1;
        let mut result = self.n;
        self.unclosed = until_close;
        loop {
            if j >= self.n {
                self.unclosed = until_close;
                result = self.n;
                break;
            }
            if self.p(j, b'}') {
                if until_close {
                    self.unclosed = false;
                    result = j + 1;
                    break;
                }
                j += 1;
                continue;
            }
            if until_close && self.recovery_point(j) {
                self.unclosed = true;
                self.out.notes |= N_UNBALANCED;
                result = j;
                break;
            }
            if self.item_cap_hit {
                // nothing more is added; skip the rest cheaply
                if until_close {
                    result = self.skip_rest_of_group(j);
                    break;
                }
                result = self.n;
                self.unclosed = false;
                break;
            }
            let nj = self.item(j, parent);
            j = if nj <= j { j + 1 } else { nj };
        }
        self.depth -= 1;
        result
    }

    /// From `j` inside a group, the index after its closing bracket.
    fn skip_rest_of_group(&mut self, j: usize) -> usize {
        let mut d = 1i32;
        let mut m = j;
        while m < self.n {
            if self.t[m].kind == T::Punct {
                match self.t[m].ch {
                    b'(' | b'[' | b'{' => d += 1,
                    b')' | b']' | b'}' => {
                        d -= 1;
                        if d == 0 {
                            self.unclosed = false;
                            return m + 1;
                        }
                    }
                    _ => {}
                }
            }
            m += 1;
        }
        self.unclosed = true;
        self.n
    }

    /// Parses the item at `j` (attributes, docs and all). Always makes progress.
    fn item(&mut self, j: usize, parent: u32) -> usize {
        let mut k = j;
        let pre = self.pre(&mut k);
        if k >= self.n || self.p(k, b'}') {
            return k;
        }
        match self.item_after_pre(&pre, k, parent) {
            Some(n) => n,
            None => self.skip_junk(k),
        }
    }

    fn is_item_start(&self, i: usize) -> bool {
        if i >= self.n || self.t[i].kind != T::Ident {
            return false;
        }
        match self.text(i) {
            b"fn" | b"pub" | b"impl" | b"struct" | b"enum" | b"trait" | b"mod" | b"use" | b"static" | b"type" | b"macro_rules" | b"extern" => true,
            b"const" => !self.p(i + 1, b'{') && !self.p(i + 1, b'|'),
            b"unsafe" => self.kw(i + 1, b"fn") || self.kw(i + 1, b"impl") || self.kw(i + 1, b"trait") || self.kw(i + 1, b"extern") || self.kw(i + 1, b"mod"),
            b"async" => self.kw(i + 1, b"fn") || self.kw(i + 1, b"unsafe"),
            b"union" => i + 2 < self.n && self.t[i + 1].kind == T::Ident && (self.p(i + 2, b'{') || self.p(i + 2, b'<')),
            _ => false,
        }
    }

    /// The tokens at `j` that are not an item: skip a macro invocation or a stray statement. It
    /// stops before a line that starts with an item keyword at the column of the junk or left of it.
    fn skip_junk(&mut self, j: usize) -> usize {
        let mut k = j;
        let col = if j < self.n { self.t[j].col } else { 0 };
        while k < self.n {
            if self.p(k, b'}') {
                break;
            }
            if k > j && self.t[k].col <= col && self.recovery_like(k) {
                break;
            }
            if self.is_open(k) {
                let brace = self.p(k, b'{');
                k = self.skip_group(k);
                if brace || self.unclosed {
                    break;
                }
                continue;
            }
            if self.p(k, b';') {
                k += 1;
                break;
            }
            k += 1;
        }
        k.max(j + 1)
    }

    /// Like `recovery_point` but for any column.
    fn recovery_like(&self, i: usize) -> bool {
        if i >= self.n || !self.first_on_line(i) {
            return false;
        }
        let t = &self.t[i];
        match t.kind {
            T::Ident => {
                let w = self.text(i);
                ITEM_KW.iter().any(|k| *k == w)
            }
            T::Punct => t.ch == b'#' && self.p(i + 1, b'['),
            _ => false,
        }
    }

    fn item_after_pre(&mut self, pre: &Pre, mut k: usize, parent: u32) -> Option<usize> {
        let first_tok = k;
        let item_col = self.t[pre.first.min(self.n - 1)].col;
        let vis = self.vis(&mut k);
        // qualifiers
        let mut flags = 0u16;
        loop {
            if k >= self.n || self.t[k].kind != T::Ident {
                break;
            }
            match self.text(k) {
                b"default" if self.kw(k + 1, b"fn") || self.kw(k + 1, b"impl") || self.kw(k + 1, b"type") || self.kw(k + 1, b"const") || self.kw(k + 1, b"unsafe") || self.kw(k + 1, b"async") => k += 1,
                b"const" if self.kw(k + 1, b"fn") || self.kw(k + 1, b"unsafe") || self.kw(k + 1, b"async") || self.kw(k + 1, b"extern") => {
                    flags |= F_CONST;
                    k += 1;
                }
                b"async" if self.kw(k + 1, b"fn") || self.kw(k + 1, b"unsafe") || self.kw(k + 1, b"const") || self.kw(k + 1, b"extern") => {
                    flags |= F_ASYNC;
                    k += 1;
                }
                b"unsafe" if self.kw(k + 1, b"fn") || self.kw(k + 1, b"impl") || self.kw(k + 1, b"trait") || self.kw(k + 1, b"extern") || self.kw(k + 1, b"mod") || self.kw(k + 1, b"const") || self.kw(k + 1, b"async") => {
                    flags |= F_UNSAFE;
                    k += 1;
                }
                b"extern" if k + 1 < self.n && self.t[k + 1].kind == T::Str && self.kw(k + 2, b"fn") => {
                    flags |= F_EXTERN;
                    k += 2;
                }
                b"extern" if self.kw(k + 1, b"fn") => {
                    flags |= F_EXTERN;
                    k += 1;
                }
                _ => break,
            }
        }
        if k >= self.n || self.t[k].kind != T::Ident {
            return None;
        }
        let saved_col = self.base_col;
        self.base_col = item_col;
        let kwd = self.text(k);
        let r = match kwd {
            b"fn" => Some(self.parse_fn(pre, vis, flags, first_tok, k, parent)),
            b"struct" => Some(self.parse_struct(pre, vis, flags, first_tok, k, parent, Kind::Struct)),
            b"union" if self.is_item_start(k) => Some(self.parse_struct(pre, vis, flags, first_tok, k, parent, Kind::Union)),
            b"enum" => Some(self.parse_enum(pre, vis, flags, first_tok, k, parent)),
            b"trait" => Some(self.parse_trait(pre, vis, flags, first_tok, k, parent)),
            b"impl" => Some(self.parse_impl(pre, flags, first_tok, k, parent)),
            b"mod" => Some(self.parse_mod(pre, vis, flags, first_tok, k, parent)),
            b"use" => Some(self.parse_use(pre, vis, first_tok, k, parent)),
            b"type" => Some(self.parse_type(pre, vis, flags, first_tok, k, parent)),
            b"const" | b"static" if !self.p(k + 1, b'{') && !self.p(k + 1, b'|') => Some(self.parse_const(pre, vis, flags, first_tok, k, parent)),
            b"macro_rules" if self.p(k + 1, b'!') => Some(self.parse_macro_rules(pre, vis, first_tok, k, parent)),
            b"macro" if k + 1 < self.n && self.t[k + 1].kind == T::Ident => Some(self.parse_macro2(pre, vis, first_tok, k, parent)),
            b"extern" => Some(self.parse_extern(pre, vis, first_tok, k, parent)),
            _ => None,
        };
        self.base_col = saved_col;
        r
    }

    // ---- the item kinds ----

    /// Reads the tokens from `k` to the first token at the top level that is one of the
    /// terminators `;` `{` `}` or a recovery point, skipping groups and generics. Returns its index.
    fn to_body_or_end(&mut self, mut k: usize) -> usize {
        while k < self.n {
            if self.p(k, b'{') || self.p(k, b';') || self.p(k, b'}') {
                return k;
            }
            if self.is_open(k) {
                k = self.skip_group(k);
                continue;
            }
            if k > 0 && self.recovery_point(k) {
                return k;
            }
            k += 1;
        }
        self.n
    }

    /// The token of the base name of the type in `a..b`, when there is one.
    fn base_tok(&mut self, mut a: usize, b: usize) -> Option<usize> {
        let b = b.min(self.n);
        while a < b {
            let t = self.t[a];
            match t.kind {
                T::Lifetime => a += 1,
                T::Punct if matches!(t.ch, b'&' | b'*' | b'?') => a += 1,
                T::Ident => {
                    let w = self.text(a);
                    match w {
                        b"mut" | b"const" | b"dyn" | b"impl" | b"unsafe" | b"extern" | b"for" => {
                            if w == b"for" && self.p(a + 1, b'<') {
                                a = self.skip_angle(a + 1);
                            } else {
                                a += 1;
                            }
                        }
                        _ => break,
                    }
                }
                T::Str => a += 1,
                _ => break,
            }
        }
        if a >= b {
            return None;
        }
        if self.t[a].kind != T::Ident {
            return Some(a);
        }
        let mut last = a;
        let mut m = a + 1;
        while m + 1 < b && self.t[m].kind == T::PathSep && self.t[m + 1].kind == T::Ident {
            last = m + 1;
            m += 2;
        }
        Some(last)
    }

    /// The base name of the type that starts at `a` and ends before `b`: `Foo` for `&'a mut foo::Foo<T>`.
    fn base_name(&mut self, a: usize, b: usize) -> u32 {
        let Some(k) = self.base_tok(a, b) else {
            return NO_STR;
        };
        let t = self.t[k];
        match t.kind {
            T::Punct => match t.ch {
                b'(' => self.id(b"()"),
                b'[' => self.id(b"[]"),
                b'!' => self.id(b"!"),
                _ => NO_STR,
            },
            T::Ident => {
                if self.text(k) == b"fn" {
                    return self.id(b"fn");
                }
                self.name_id(k)
            }
            _ => NO_STR,
        }
    }

    /// The index after the type that starts at `k`: up to a `,` `;` `=` `{` `}` `)` `]` or `where`
    /// at the top level (generics and groups are skipped), but not past `limit`.
    fn skip_type(&mut self, mut k: usize, limit: usize) -> usize {
        let limit = limit.min(self.n);
        let mut ang = 0i32;
        while k < limit {
            let t = self.t[k];
            match t.kind {
                T::Punct => match t.ch {
                    b'<' => ang += 1,
                    b'>' => {
                        if ang > 0 {
                            ang -= 1
                        }
                    }
                    b',' | b';' | b'=' if ang == 0 => return k,
                    b'}' | b')' | b']' => return k,
                    b'{' => {
                        if ang == 0 {
                            return k;
                        }
                        k = self.skip_group(k);
                        continue;
                    }
                    b'(' | b'[' => {
                        k = self.skip_group(k);
                        continue;
                    }
                    _ => {}
                },
                T::Ident => {
                    if ang == 0 && self.text(k) == b"where" {
                        return k;
                    }
                    if k > 0 && ang == 0 && self.recovery_point(k) {
                        return k;
                    }
                }
                _ => {}
            }
            k += 1;
        }
        k
    }

    fn parse_fn(&mut self, pre: &Pre, vis: u8, flags: u16, first_tok: usize, kwi: usize, parent: u32) -> usize {
        let name_i = kwi + 1;
        if name_i >= self.n || self.t[name_i].kind != T::Ident {
            return self.skip_junk(kwi);
        }
        let Some(idx) = self.push(Kind::Fn, pre, vis, flags, Some(name_i), first_tok, parent) else {
            return self.skip_junk(kwi);
        };
        let mut k = name_i + 1;
        if self.p(k, b'<') {
            k = self.skip_angle(k);
        }
        if self.p(k, b'(') {
            // a `self` parameter?
            let mut m = k + 1;
            while m < self.n && (self.p(m, b'&') || self.t[m].kind == T::Lifetime || self.kw(m, b"mut")) {
                m += 1;
            }
            if self.kw(m, b"self") {
                self.out.items[idx].flags |= F_HAS_SELF;
            }
            k = self.skip_group(k);
        }
        if k < self.n && self.t[k].kind == T::Arrow {
            let a = k + 1;
            let z = self.to_ret_end(a);
            let ret = self.base_name(a, z);
            self.out.items[idx].extra = ret;
            k = z;
        }
        let k = self.to_body_or_end(k);
        let start_in_body = self.in_body;
        if self.p(k, b'{') {
            self.out.items[idx].flags |= F_HAS_BODY;
            let after = self.body(k, idx as u32);
            if self.unclosed {
                self.out.items[idx].flags |= F_UNCLOSED;
            }
            self.in_body = start_in_body;
            self.finish(idx, after.saturating_sub(1), k);
            after
        } else {
            let mut after = k;
            if self.p(k, b';') {
                after = k + 1;
            }
            self.finish(idx, after.saturating_sub(1).max(kwi), k);
            after
        }
    }

    /// The end of a return type: `{`, `;`, `where`, or a recovery point at the top level.
    fn to_ret_end(&mut self, mut k: usize) -> usize {
        while k < self.n {
            if self.p(k, b'{') || self.p(k, b';') || self.p(k, b'}') || self.kw(k, b"where") {
                return k;
            }
            if self.p(k, b'<') {
                k = self.skip_angle(k);
                continue;
            }
            if self.is_open(k) {
                k = self.skip_group(k);
                continue;
            }
            if self.recovery_point(k) {
                return k;
            }
            k += 1;
        }
        self.n
    }

    /// The body of a function: `open` is its `{`. Finds the nested items. Returns the index after
    /// the closing brace; `self.unclosed` says whether the brace was found.
    fn body(&mut self, open: usize, parent: u32) -> usize {
        if self.depth >= self.lim.max_depth {
            self.out.notes |= N_DEPTH_CAPPED;
            return self.skip_group(open);
        }
        self.depth += 1;
        let saved_in_body = self.in_body;
        self.in_body = true;
        let mut j = open + 1;
        let mut stmt = true;
        let mut result = self.n;
        let mut closed = false;
        while j < self.n {
            let t = self.t[j];
            if t.col <= self.base_col && j > open && self.recovery_point(j) {
                result = j;
                closed = false;
                break;
            }
            if t.kind == T::Punct {
                match t.ch {
                    b'}' => {
                        result = j + 1;
                        closed = true;
                        break;
                    }
                    b'{' => {
                        let after = self.body(j, parent);
                        if self.unclosed {
                            result = after;
                            closed = false;
                            // the inner block gave up at a recovery point: so does this one
                            j = after;
                            self.depth -= 1;
                            self.in_body = saved_in_body;
                            self.unclosed = true;
                            return j;
                        }
                        j = after;
                        stmt = true;
                        continue;
                    }
                    b'(' | b'[' => {
                        j = self.skip_group(j);
                        if self.unclosed {
                            result = j;
                            self.depth -= 1;
                            self.in_body = saved_in_body;
                            return j;
                        }
                        stmt = false;
                        continue;
                    }
                    b';' => {
                        stmt = true;
                        j += 1;
                        continue;
                    }
                    b'#' if stmt && self.p(j + 1, b'[') => {
                        let mut k = j;
                        let pre = self.pre(&mut k);
                        if k < self.n && self.is_item_start(k) {
                            let nj = self.item_after_pre(&pre, k, parent).unwrap_or(k + 1);
                            j = nj.max(j + 1);
                        } else {
                            j = k.max(j + 1);
                        }
                        stmt = true;
                        continue;
                    }
                    _ => {}
                }
            } else if t.kind == T::Ident {
                if stmt && self.is_item_start(j) {
                    let pre = Pre { doc_start: 0, doc_end: 0, flags: 0, derive: NO_STR, path_attr: NO_STR, first: j };
                    if let Some(nj) = self.item_after_pre(&pre, j, parent) {
                        j = nj.max(j + 1);
                        stmt = true;
                        continue;
                    }
                }
                stmt = false;
            } else if t.kind == T::DocOuter || t.kind == T::DocInner {
                // a doc comment on a statement
            } else {
                stmt = false;
            }
            j += 1;
        }
        self.depth -= 1;
        self.in_body = saved_in_body;
        self.unclosed = !closed;
        if !closed {
            self.out.notes |= N_UNBALANCED;
            if result == self.n && j >= self.n {
                result = self.n;
            }
        }
        result
    }

    fn parse_struct(&mut self, pre: &Pre, vis: u8, flags: u16, first_tok: usize, kwi: usize, parent: u32, kind: Kind) -> usize {
        let name_i = kwi + 1;
        if name_i >= self.n || self.t[name_i].kind != T::Ident {
            return self.skip_junk(kwi);
        }
        let Some(idx) = self.push(kind, pre, vis, flags, Some(name_i), first_tok, parent) else {
            return self.skip_junk(kwi);
        };
        let mut k = name_i + 1;
        if self.p(k, b'<') {
            k = self.skip_angle(k);
        }
        if self.p(k, b'(') {
            // a tuple struct
            let sig = k;
            let (after, closed) = self.group_inner(k);
            self.fields(k + 1, if closed { after - 1 } else { after }, idx as u32, true, vis);
            let mut z = after;
            let w = self.to_body_or_end(z);
            if self.p(w, b';') {
                z = w + 1;
            } else {
                z = w;
            }
            self.out.items[idx].flags |= F_HAS_BODY;
            if !closed {
                self.out.items[idx].flags |= F_UNCLOSED;
            }
            self.finish(idx, z.saturating_sub(1).max(kwi), sig);
            return z;
        }
        let k = self.to_body_or_end(k);
        if self.p(k, b'{') {
            let (after, closed) = self.group_inner(k);
            self.fields(k + 1, if closed { after - 1 } else { after }, idx as u32, false, vis);
            self.out.items[idx].flags |= F_HAS_BODY;
            if !closed {
                self.out.items[idx].flags |= F_UNCLOSED;
            }
            self.finish(idx, after.saturating_sub(1).max(kwi), k);
            after
        } else {
            let after = if self.p(k, b';') { k + 1 } else { k };
            self.finish(idx, after.saturating_sub(1).max(kwi), k);
            after
        }
    }

    /// `open` is an opening bracket: (index after the group, closed).
    fn group_inner(&mut self, open: usize) -> (usize, bool) {
        let after = self.skip_group(open);
        (after, !self.unclosed)
    }

    /// The fields in the tokens `from..to` (the inside of a group): attributes, docs, visibility,
    /// `name: Type`, or a bare `Type` in a tuple.
    fn fields(&mut self, from: usize, to: usize, parent: u32, tuple: bool, _parent_vis: u8) {
        let mut j = from;
        let mut index = 0u32;
        while j < to {
            if self.item_cap_hit || !self.can_push() {
                return;
            }
            let mut k = j;
            let pre = self.pre(&mut k);
            if k >= to {
                return;
            }
            let first = k;
            let vis = self.vis(&mut k);
            if tuple {
                let z = self.skip_type(k, to);
                let z = z.max(k + 1).min(to.max(k + 1));
                let name = index.to_string();
                index += 1;
                let nid = self.id(name.as_bytes());
                let ty = self.base_name(k, z);
                if let Some(idx) = self.push(Kind::Field, &pre, vis, 0, None, first, parent) {
                    let it = &mut self.out.items[idx];
                    it.name = nid;
                    it.extra = ty;
                    it.name_start = self.t[k.min(self.n - 1)].start;
                    it.name_len = 0;
                    it.name_col = self.t[k.min(self.n - 1)].col;
                    self.finish(idx, z.saturating_sub(1).max(k), z);
                }
                j = z;
            } else if k < self.n && self.t[k].kind == T::Ident && self.p(k + 1, b':') {
                let z = self.skip_type(k + 2, to);
                let ty = self.base_name(k + 2, z);
                if let Some(idx) = self.push(Kind::Field, &pre, vis, 0, Some(k), first, parent) {
                    self.out.items[idx].extra = ty;
                    self.finish(idx, z.saturating_sub(1).max(k), k + 1);
                    // the signature of a field is `name: Type`, so its end is the end of the type
                    let end = self.out.items[idx].end;
                    self.out.items[idx].sig_end = end;
                }
                j = z;
            } else {
                // not a field: skip to the next comma
                let z = self.skip_type(k, to);
                j = z.max(k + 1);
            }
            if j < to && self.p(j, b',') {
                j += 1;
            }
            if j <= k {
                j = k + 1;
            }
        }
    }

    fn parse_enum(&mut self, pre: &Pre, vis: u8, flags: u16, first_tok: usize, kwi: usize, parent: u32) -> usize {
        let name_i = kwi + 1;
        if name_i >= self.n || self.t[name_i].kind != T::Ident {
            return self.skip_junk(kwi);
        }
        let Some(idx) = self.push(Kind::Enum, pre, vis, flags, Some(name_i), first_tok, parent) else {
            return self.skip_junk(kwi);
        };
        let mut k = name_i + 1;
        if self.p(k, b'<') {
            k = self.skip_angle(k);
        }
        let k = self.to_body_or_end(k);
        if !self.p(k, b'{') {
            let after = if self.p(k, b';') { k + 1 } else { k };
            self.finish(idx, after.saturating_sub(1).max(kwi), k);
            return after;
        }
        let (after, closed) = self.group_inner(k);
        let to = if closed { after - 1 } else { after };
        let mut j = k + 1;
        while j < to {
            if self.item_cap_hit {
                break;
            }
            let mut m = j;
            let vpre = self.pre(&mut m);
            if m >= to {
                break;
            }
            if self.t[m].kind != T::Ident {
                j = m + 1;
                continue;
            }
            let first = m;
            let vname = m;
            let Some(vidx) = self.push(Kind::Variant, &vpre, VIS_PUB, 0, Some(vname), first, idx as u32) else {
                break;
            };
            let mut z = m + 1;
            if self.p(z, b'(') {
                let (a, c) = self.group_inner(z);
                self.fields(z + 1, if c { a - 1 } else { a }, vidx as u32, true, VIS_PUB);
                z = a;
            } else if self.p(z, b'{') {
                let (a, c) = self.group_inner(z);
                self.fields(z + 1, if c { a - 1 } else { a }, vidx as u32, false, VIS_PUB);
                z = a;
            }
            let sig = z;
            if self.p(z, b'=') {
                // a discriminant: up to the next comma at the top level
                let mut d = z + 1;
                while d < to && !self.p(d, b',') {
                    if self.is_open(d) {
                        d = self.skip_group(d);
                    } else {
                        d += 1;
                    }
                }
                z = d;
            }
            self.finish(vidx, z.saturating_sub(1).max(vname), sig);
            // stray tokens up to the comma
            while z < to && !self.p(z, b',') {
                z += 1;
            }
            j = z + 1;
        }
        self.out.items[idx].flags |= F_HAS_BODY;
        if !closed {
            self.out.items[idx].flags |= F_UNCLOSED;
        }
        self.finish(idx, after.saturating_sub(1).max(kwi), k);
        after
    }

    fn parse_trait(&mut self, pre: &Pre, vis: u8, flags: u16, first_tok: usize, kwi: usize, parent: u32) -> usize {
        let name_i = kwi + 1;
        if name_i >= self.n || self.t[name_i].kind != T::Ident {
            return self.skip_junk(kwi);
        }
        let Some(idx) = self.push(Kind::Trait, pre, vis, flags, Some(name_i), first_tok, parent) else {
            return self.skip_junk(kwi);
        };
        let mut k = name_i + 1;
        if self.p(k, b'<') {
            k = self.skip_angle(k);
        }
        let k = self.to_body_or_end(k);
        if self.p(k, b'{') {
            let after = self.items_until(k + 1, true, idx as u32);
            self.out.items[idx].flags |= F_HAS_BODY;
            if self.unclosed {
                self.out.items[idx].flags |= F_UNCLOSED;
            }
            self.finish(idx, after.saturating_sub(1).max(kwi), k);
            after
        } else {
            let after = if self.p(k, b';') { k + 1 } else { k };
            self.finish(idx, after.saturating_sub(1).max(kwi), k);
            after
        }
    }

    fn parse_impl(&mut self, pre: &Pre, flags: u16, first_tok: usize, kwi: usize, parent: u32) -> usize {
        let mut k = kwi + 1;
        if self.p(k, b'<') {
            k = self.skip_angle(k);
        }
        if self.kw(k, b"const") {
            k += 1;
        }
        if self.p(k, b'!') {
            k += 1;
        }
        let ty_start = k;
        let mut for_at: Option<usize> = None;
        let mut m = k;
        let mut where_at: Option<usize> = None;
        while m < self.n {
            if self.p(m, b'{') || self.p(m, b';') || self.p(m, b'}') {
                break;
            }
            if m > kwi && self.recovery_point(m) {
                break;
            }
            if self.p(m, b'<') {
                m = self.skip_angle(m);
                continue;
            }
            if self.is_open(m) {
                m = self.skip_group(m);
                continue;
            }
            if self.kw(m, b"for") && !self.p(m + 1, b'<') && for_at.is_none() && where_at.is_none() {
                for_at = Some(m);
            }
            if self.kw(m, b"where") && where_at.is_none() {
                where_at = Some(m);
            }
            m += 1;
        }
        let header_end = where_at.unwrap_or(m);
        let (ty_a, trait_range) = match for_at {
            Some(f) => (f + 1, Some((ty_start, f))),
            None => (ty_start, None),
        };
        let ty = self.base_name(ty_a, header_end);
        let tr = match trait_range {
            Some((a, b)) => self.base_name(a, b),
            None => NO_STR,
        };
        let name_tok = self.base_tok(ty_a, header_end);
        let mut fl = flags;
        if for_at.is_some() {
            fl |= F_TRAIT_IMPL;
        }
        let Some(idx) = self.push(Kind::Impl, pre, VIS_PRIVATE, fl, name_tok, first_tok, parent) else {
            return self.skip_junk(kwi);
        };
        self.out.items[idx].extra = ty;
        self.out.items[idx].extra2 = tr;
        self.out.items[idx].name = ty;
        let k = self.to_body_or_end(m);
        if self.p(k, b'{') {
            let after = self.items_until(k + 1, true, idx as u32);
            self.out.items[idx].flags |= F_HAS_BODY;
            if self.unclosed {
                self.out.items[idx].flags |= F_UNCLOSED;
            }
            self.finish(idx, after.saturating_sub(1).max(kwi), k);
            after
        } else {
            let after = if self.p(k, b';') { k + 1 } else { k };
            self.finish(idx, after.saturating_sub(1).max(kwi), k);
            after
        }
    }

    fn parse_mod(&mut self, pre: &Pre, vis: u8, flags: u16, first_tok: usize, kwi: usize, parent: u32) -> usize {
        let name_i = kwi + 1;
        if name_i >= self.n || self.t[name_i].kind != T::Ident {
            return self.skip_junk(kwi);
        }
        let saved_test = self.test_ctx;
        let Some(idx) = self.push(Kind::Mod, pre, vis, flags, Some(name_i), first_tok, parent) else {
            return self.skip_junk(kwi);
        };
        let k = name_i + 1;
        if self.p(k, b'{') {
            if self.out.items[idx].flags & F_CFG_TEST != 0 {
                self.test_ctx = true;
            }
            let saved = self.in_body;
            let after = self.items_until(k + 1, true, idx as u32);
            self.in_body = saved;
            self.test_ctx = saved_test;
            self.out.items[idx].flags |= F_HAS_BODY;
            if self.unclosed {
                self.out.items[idx].flags |= F_UNCLOSED;
            }
            self.finish(idx, after.saturating_sub(1).max(kwi), k);
            after
        } else {
            let after = if self.p(k, b';') { k + 1 } else { k };
            self.finish(idx, after.saturating_sub(1).max(kwi), k);
            after
        }
    }

    fn parse_type(&mut self, pre: &Pre, vis: u8, flags: u16, first_tok: usize, kwi: usize, parent: u32) -> usize {
        let name_i = kwi + 1;
        if name_i >= self.n || self.t[name_i].kind != T::Ident {
            return self.skip_junk(kwi);
        }
        let Some(idx) = self.push(Kind::TypeAlias, pre, vis, flags, Some(name_i), first_tok, parent) else {
            return self.skip_junk(kwi);
        };
        let mut k = name_i + 1;
        let mut eq = None;
        while k < self.n {
            if self.p(k, b';') || self.p(k, b'}') {
                break;
            }
            if self.p(k, b'=') && eq.is_none() {
                eq = Some(k);
            }
            if self.p(k, b'<') {
                k = self.skip_angle(k);
                continue;
            }
            if self.is_open(k) {
                k = self.skip_group(k);
                continue;
            }
            if self.recovery_point(k) {
                break;
            }
            k += 1;
        }
        if let Some(e) = eq {
            let z = self.to_ret_end(e + 1);
            let ty = self.base_name(e + 1, z);
            self.out.items[idx].extra = ty;
        }
        let after = if self.p(k, b';') { k + 1 } else { k };
        self.finish(idx, after.saturating_sub(1).max(kwi), eq.unwrap_or(k));
        after
    }

    fn parse_const(&mut self, pre: &Pre, vis: u8, flags: u16, first_tok: usize, kwi: usize, parent: u32) -> usize {
        let is_static = self.kw(kwi, b"static");
        let mut name_i = kwi + 1;
        if is_static && self.kw(name_i, b"mut") {
            name_i += 1;
        }
        if name_i >= self.n || self.t[name_i].kind != T::Ident {
            return self.skip_junk(kwi);
        }
        let kind = if is_static { Kind::Static } else { Kind::Const };
        let Some(idx) = self.push(kind, pre, vis, flags, Some(name_i), first_tok, parent) else {
            return self.skip_junk(kwi);
        };
        let mut k = name_i + 1;
        let mut ty = NO_STR;
        let mut sig = None;
        if self.p(k, b':') {
            let z = self.skip_type(k + 1, self.n);
            ty = self.base_name(k + 1, z);
            sig = Some(z);
            k = z;
        }
        while k < self.n {
            if self.p(k, b';') || self.p(k, b'}') {
                break;
            }
            if self.is_open(k) {
                k = self.skip_group(k);
                continue;
            }
            if self.recovery_point(k) {
                break;
            }
            k += 1;
        }
        self.out.items[idx].extra = ty;
        let after = if self.p(k, b';') { k + 1 } else { k };
        self.finish(idx, after.saturating_sub(1).max(kwi), sig.unwrap_or(k));
        after
    }

    fn parse_macro_rules(&mut self, pre: &Pre, vis: u8, first_tok: usize, kwi: usize, parent: u32) -> usize {
        let name_i = kwi + 2;
        if name_i >= self.n || self.t[name_i].kind != T::Ident {
            return self.skip_junk(kwi);
        }
        let Some(idx) = self.push(Kind::Macro, pre, vis, 0, Some(name_i), first_tok, parent) else {
            return self.skip_junk(kwi);
        };
        let mut k = name_i + 1;
        if self.is_open(k) {
            let brace = self.p(k, b'{');
            k = self.skip_group(k);
            if self.unclosed {
                self.out.items[idx].flags |= F_UNCLOSED;
            }
            if !brace && self.p(k, b';') {
                k += 1;
            }
        }
        self.out.items[idx].flags |= F_HAS_BODY;
        self.finish(idx, k.saturating_sub(1).max(kwi), name_i + 1);
        k
    }

    fn parse_macro2(&mut self, pre: &Pre, vis: u8, first_tok: usize, kwi: usize, parent: u32) -> usize {
        let name_i = kwi + 1;
        let Some(idx) = self.push(Kind::Macro, pre, vis, 0, Some(name_i), first_tok, parent) else {
            return self.skip_junk(kwi);
        };
        let mut k = name_i + 1;
        let mut guard = 0;
        while self.is_open(k) && guard < 4 {
            let brace = self.p(k, b'{');
            k = self.skip_group(k);
            guard += 1;
            if brace {
                break;
            }
        }
        self.out.items[idx].flags |= F_HAS_BODY;
        self.finish(idx, k.saturating_sub(1).max(kwi), name_i + 1);
        k
    }

    fn parse_extern(&mut self, pre: &Pre, vis: u8, first_tok: usize, kwi: usize, parent: u32) -> usize {
        // extern crate a as b;
        if self.kw(kwi + 1, b"crate") {
            let name_i = kwi + 2;
            if name_i >= self.n || self.t[name_i].kind != T::Ident {
                return self.skip_junk(kwi);
            }
            let mut name_tok = name_i;
            let mut k = name_i + 1;
            if self.kw(k, b"as") && k + 1 < self.n && self.t[k + 1].kind == T::Ident {
                name_tok = k + 1;
                k += 2;
            }
            let Some(idx) = self.push(Kind::ExternCrate, pre, vis, 0, Some(name_tok), first_tok, parent) else {
                return self.skip_junk(kwi);
            };
            let crate_name = self.name_id(name_i);
            self.out.items[idx].extra = crate_name;
            let k = self.to_body_or_end(k);
            let after = if self.p(k, b';') { k + 1 } else { k };
            self.finish(idx, after.saturating_sub(1).max(kwi), k);
            return after;
        }
        // extern "C" { items }
        let mut k = kwi + 1;
        if k < self.n && self.t[k].kind == T::Str {
            k += 1;
        }
        if self.p(k, b'{') {
            let saved_flags = self.test_ctx;
            let n0 = self.out.items.len();
            let after = self.items_until(k + 1, true, parent);
            self.test_ctx = saved_flags;
            for it in &mut self.out.items[n0..] {
                it.flags |= F_EXTERN;
            }
            return after;
        }
        self.skip_junk(kwi)
    }

    // ---- use ----

    fn parse_use(&mut self, pre: &Pre, vis: u8, _first_tok: usize, kwi: usize, parent: u32) -> usize {
        let mut leaves = 0u32;
        let mut flags = 0u16;
        if pre.flags & F_CFG_TEST != 0 || self.test_ctx {
            flags |= U_CFG_TEST;
        }
        let k = self.use_tree(kwi + 1, "", vis, flags, parent, &mut leaves, 0);
        if self.p(k, b';') {
            return k + 1;
        }
        k
    }

    #[allow(clippy::too_many_arguments)]
    fn use_tree(&mut self, mut j: usize, prefix: &str, vis: u8, flags: u16, parent: u32, leaves: &mut u32, depth: u32) -> usize {
        let mut path = prefix.to_string();
        if depth > 64 {
            return j;
        }
        if j < self.n && self.t[j].kind == T::PathSep {
            j += 1;
        }
        loop {
            if j >= self.n {
                return j;
            }
            let t = self.t[j];
            if t.kind == T::Punct && t.ch == b'{' {
                return self.use_group(j, &path, vis, flags, parent, leaves, depth);
            }
            if t.kind == T::Punct && t.ch == b'*' {
                self.use_leaf(&path, NO_STR, j, j + 1, vis, flags, parent, leaves, true);
                return j + 1;
            }
            if t.kind != T::Ident || self.text(j) == b"as" {
                return j;
            }
            let seg = String::from_utf8_lossy(self.text(j)).into_owned();
            let seg = seg.strip_prefix("r#").unwrap_or(&seg).to_string();
            let seg_tok = j;
            j += 1;
            let more = j < self.n && self.t[j].kind == T::PathSep;
            if seg == "self" && !path.is_empty() && !more {
                // `a::{self}`: the module itself
                let default_alias = path.rsplit("::").next().unwrap_or("").to_string();
                let (alias, nj) = self.use_alias(j, &default_alias);
                self.use_leaf(&path, alias, seg_tok, nj, vis, flags, parent, leaves, false);
                return nj;
            }
            if !path.is_empty() {
                path.push_str("::");
            }
            path.push_str(&seg);
            if more {
                j += 1;
                continue;
            }
            let (alias, nj) = self.use_alias(j, &seg);
            self.use_leaf(&path, alias, seg_tok, nj, vis, flags, parent, leaves, false);
            return nj;
        }
    }

    /// `as name` or `as _` at `j`. Returns the alias id and the index after it.
    fn use_alias(&mut self, j: usize, default: &str) -> (u32, usize) {
        if self.kw(j, b"as") && j + 1 < self.n && self.t[j + 1].kind == T::Ident {
            let w = self.text(j + 1);
            if w == b"_" {
                return (NO_STR, j + 2);
            }
            let id = self.name_id(j + 1);
            return (id, j + 2);
        }
        (self.id(default.as_bytes()), j)
    }

    #[allow(clippy::too_many_arguments)]
    fn use_group(&mut self, open: usize, path: &str, vis: u8, flags: u16, parent: u32, leaves: &mut u32, depth: u32) -> usize {
        let mut j = open + 1;
        while j < self.n {
            if self.p(j, b'}') {
                return j + 1;
            }
            if self.p(j, b',') {
                j += 1;
                continue;
            }
            if *leaves >= self.lim.max_use_leaves {
                self.out.notes |= N_USE_CAPPED;
                return self.skip_rest_of_group(j);
            }
            if self.recovery_point(j) || self.p(j, b';') {
                return j;
            }
            let nj = self.use_tree(j, path, vis, flags, parent, leaves, depth + 1);
            j = if nj <= j { j + 1 } else { nj };
        }
        j
    }

    #[allow(clippy::too_many_arguments)]
    fn use_leaf(&mut self, path: &str, alias: u32, tok_a: usize, tok_z: usize, vis: u8, flags: u16, parent: u32, leaves: &mut u32, glob: bool) {
        if *leaves >= self.lim.max_use_leaves {
            self.out.notes |= N_USE_CAPPED;
            return;
        }
        *leaves += 1;
        let pid = self.id(path.as_bytes());
        let a = self.t[tok_a.min(self.n - 1)];
        let z = self.t[tok_z.saturating_sub(1).min(self.n - 1)];
        let mut fl = flags;
        if glob {
            fl |= U_GLOB;
        }
        if !glob && alias == NO_STR {
            fl |= U_BLANK;
        }
        self.out.uses.push(UseRec { path: pid, alias, parent, start: a.start, end: z.end, line: a.line, flags: fl, vis });
    }
}

#[cfg(test)]
#[path = "scan_rust_test.rs"]
mod tests;

#[cfg(test)]
#[path = "scan_rust_real_test.rs"]
mod real_tests;
