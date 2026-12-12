//! The Go declaration scanner: `package`, `import` (blocks, aliases, dot, blank), `func` and
//! methods (with the receiver type), `type` (struct with fields, interface with methods, alias,
//! defined type), `const` and `var` (blocks, iota groups). Function bodies are skipped by bracket
//! matching. It needs no complete file: a group that was never closed ends at the next line that
//! starts with `func`, `type`, `var`, `const` or `import` in column 0.

use crate::lex_go::lex_go;
use crate::limits::Limits;
use crate::model::*;
use crate::strings::NO_STR;
use crate::tok::*;

/// A scanner that keeps its token buffer between files (one per thread).
pub struct GoScanner {
    toks: Vec<Tok>,
}

impl Default for GoScanner {
    fn default() -> Self {
        GoScanner::new()
    }
}

impl GoScanner {
    pub fn new() -> GoScanner {
        GoScanner { toks: Vec::new() }
    }

    /// Scans the text of one Go file.
    pub fn scan(&mut self, src: &[u8], lim: &Limits) -> FileScan {
        let info = lex_go(src, lim, &mut self.toks);
        let mut g = G { src, t: &self.toks, n: self.toks.len(), out: FileScan::new(Lang::Go), lim: *lim, unclosed: false, item_cap_hit: false };
        g.out.bytes = src.len().min(u32::MAX as usize) as u32;
        g.out.lines = info.lines;
        if info.long_lines > 0 {
            g.out.notes |= N_LONG_LINES;
        }
        if info.tokens_capped {
            g.out.notes |= N_TOKENS_CAPPED;
        }
        if info.unterminated {
            g.out.notes |= N_UNTERMINATED;
        }
        if std::str::from_utf8(src).is_err() {
            g.out.notes |= N_LOSSY_UTF8;
        }
        g.top();
        let mut out = g.out;
        out.bloom = crate::bloom::build(src, &self.toks);
        out
    }
}

/// Scans one file with a fresh token buffer.
pub fn scan_go(src: &[u8], lim: &Limits) -> FileScan {
    GoScanner::new().scan(src, lim)
}

struct G<'a> {
    src: &'a [u8],
    t: &'a [Tok],
    n: usize,
    out: FileScan,
    lim: Limits,
    unclosed: bool,
    item_cap_hit: bool,
}

/// Is the first byte of `name` an upper case letter (an exported name)?
pub fn is_exported(name: &[u8]) -> bool {
    match name.first() {
        Some(b) if b.is_ascii() => b.is_ascii_uppercase(),
        Some(_) => std::str::from_utf8(name).ok().and_then(|s| s.chars().next()).map(|c| c.is_uppercase()).unwrap_or(false),
        None => false,
    }
}

impl<'a> G<'a> {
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

    fn id(&mut self, b: &[u8]) -> u32 {
        self.out.strings.intern(b)
    }

    fn name_id(&mut self, i: usize) -> u32 {
        let b = self.text(i);
        self.out.strings.intern(b)
    }

    /// The first token at or after `k` that is not a comment.
    fn sc(&self, mut k: usize) -> usize {
        while k < self.n && self.t[k].kind == T::DocOuter {
            k += 1;
        }
        k
    }

    fn first_on_line(&self, i: usize) -> bool {
        i == 0 || self.t[i - 1].line < self.t[i].line
    }

    /// A line that starts a top-level declaration: the sign of a group that was never closed.
    fn recovery_point(&self, i: usize) -> bool {
        if i >= self.n || self.t[i].col != 0 || self.t[i].kind != T::Ident || !self.first_on_line(i) {
            return false;
        }
        matches!(self.text(i), b"func" | b"type" | b"var" | b"const" | b"import")
    }

    fn skip_group(&mut self, i: usize) -> usize {
        let mut d = 0i32;
        let mut m = i;
        while m < self.n {
            let t = self.t[m];
            if m > i && t.col == 0 && self.recovery_point(m) {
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

    /// The comment group that ends on the line before token `i` (the doc of a declaration).
    fn doc_before(&self, i: usize) -> (u32, u32) {
        let mut k = i;
        let mut want_line = self.t[i.min(self.n - 1)].line;
        let mut first = 0u32;
        let mut last = 0u32;
        while k > 0 {
            let c = self.t[k - 1];
            if c.kind != T::DocOuter {
                break;
            }
            let nl = self.src[c.start as usize..c.end as usize].iter().filter(|b| **b == b'\n').count() as u32;
            let end_line = c.line + nl;
            if end_line + 1 != want_line {
                break;
            }
            if last == 0 {
                last = c.end;
            }
            first = c.start;
            want_line = c.line;
            k -= 1;
        }
        if first == 0 && last == 0 {
            (0, 0)
        } else {
            (first, last)
        }
    }

    fn can_push(&mut self) -> bool {
        if self.out.items.len() >= self.lim.max_items_per_file as usize {
            self.out.notes |= N_ITEMS_CAPPED;
            self.item_cap_hit = true;
            return false;
        }
        true
    }

    fn push(&mut self, kind: Kind, flags: u16, name_tok: Option<usize>, first_tok: usize, parent: u32) -> Option<usize> {
        if !self.can_push() {
            return None;
        }
        let ft = self.t[first_tok.min(self.n - 1)];
        let (doc_start, doc_end) = self.doc_before(first_tok);
        let (name, name_start, name_len, name_col, vis) = match name_tok {
            Some(k) if k < self.n => {
                let t = self.t[k];
                let b = self.text(k);
                let v = if is_exported(b) { VIS_PUB } else { VIS_PRIVATE };
                (self.name_id(k), t.start, (t.end - t.start).min(65535) as u16, t.col, v)
            }
            _ => (NO_STR, ft.start, 0, ft.col, VIS_PRIVATE),
        };
        self.out.items.push(Item {
            kind,
            vis,
            flags,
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
            doc_start,
            doc_end,
            extra: NO_STR,
            extra2: NO_STR,
        });
        Some(self.out.items.len() - 1)
    }

    fn finish(&mut self, idx: usize, last: usize, sig: usize) {
        let last = last.min(self.n.saturating_sub(1));
        let lt = self.t[last];
        let it = &mut self.out.items[idx];
        it.end = lt.end.max(it.end);
        it.line_end = lt.line.max(it.line);
        let sig_end = if sig < self.n { self.t[sig].start } else { lt.end };
        it.sig_end = sig_end.max(it.name_start).min(it.end);
    }

    // ---- the file ----

    fn top(&mut self) {
        let mut j = 0;
        while j < self.n {
            if self.item_cap_hit {
                return;
            }
            let t = self.t[j];
            let nj = if t.kind == T::Ident {
                match self.text(j) {
                    b"package" => self.package(j),
                    b"import" => self.import(j),
                    b"func" => self.func(j),
                    b"type" => self.type_decl(j),
                    b"const" => self.value_decl(j, Kind::Const),
                    b"var" => self.value_decl(j, Kind::Var),
                    _ => j + 1,
                }
            } else if self.is_open(j) {
                self.skip_group(j)
            } else {
                j + 1
            };
            j = if nj <= j { j + 1 } else { nj };
        }
    }

    fn package(&mut self, j: usize) -> usize {
        let k = j + 1;
        if k < self.n && self.t[k].kind == T::Ident && self.t[k].line == self.t[j].line {
            let id = self.name_id(k);
            self.out.package = id;
            if let Some(idx) = self.push(Kind::Package, 0, Some(k), j, NO_PARENT) {
                self.finish(idx, k, k + 1);
            }
            return k + 1;
        }
        j + 1
    }

    // ---- imports ----

    fn import(&mut self, j: usize) -> usize {
        let k = self.sc(j + 1);
        if self.p(k, b'(') {
            let after = self.skip_group(k);
            let inner_end = if self.unclosed { after } else { after - 1 };
            let mut m = k + 1;
            while m < inner_end {
                if self.t[m].kind == T::DocOuter {
                    m += 1;
                    continue;
                }
                let e = self.spec_end(m, inner_end);
                self.import_spec(m, e);
                m = if e <= m { m + 1 } else { e };
                if self.p(m, b';') {
                    m += 1;
                }
            }
            return after;
        }
        let e = self.spec_end(k, self.n);
        self.import_spec(k, e);
        e.max(j + 1)
    }

    fn import_spec(&mut self, s: usize, e: usize) {
        let mut k = s;
        let mut alias = NO_STR;
        let mut flags = 0u16;
        if k < e && self.t[k].kind == T::Ident {
            if self.text(k) == b"_" {
                flags |= U_BLANK;
            } else {
                alias = self.name_id(k);
                flags |= U_NAMED;
            }
            k += 1;
        } else if self.p(k, b'.') {
            flags |= U_DOT;
            k += 1;
        }
        if k < e && self.t[k].kind == T::Str {
            let raw = self.text(k);
            if raw.len() >= 2 {
                let inner = &raw[1..raw.len() - 1];
                let path = self.id(inner);
                let t = self.t[k];
                let first = self.t[s];
                self.out.uses.push(UseRec { path, alias, parent: NO_PARENT, start: first.start, end: t.end, line: t.line, flags, vis: VIS_PRIVATE });
            }
        }
    }

    /// The end (exclusive) of the declaration or spec that starts at `k`: a `;`, a line break at
    /// the top level (unless the line ends with an operator), or `bound`. Groups are skipped.
    fn spec_end(&mut self, k: usize, bound: usize) -> usize {
        let bound = bound.min(self.n);
        let mut m = k;
        while m < bound {
            if self.p(m, b';') {
                return m;
            }
            if m > k && self.t[m].line > self.t[m - 1].line && !self.continues(m - 1) {
                return m;
            }
            if self.is_open(m) {
                let a = self.skip_group(m);
                if self.unclosed {
                    return a.min(bound);
                }
                m = a;
                continue;
            }
            m += 1;
        }
        m.min(bound)
    }

    /// Does the line continue after token `i` (a binary operator, a comma, a dot)?
    fn continues(&self, i: usize) -> bool {
        let t = &self.t[i];
        match t.kind {
            T::Punct => matches!(t.ch, b',' | b'.' | b'+' | b'-' | b'*' | b'/' | b'%' | b'&' | b'|' | b'^' | b'<' | b'>' | b'=' | b'!' | b':' | b'('),
            T::Define => true,
            T::DocOuter => i > 0 && self.t[i - 1].line == t.line && self.continues(i - 1),
            _ => false,
        }
    }

    // ---- functions ----

    fn func(&mut self, j: usize) -> usize {
        let mut k = j + 1;
        let mut kind = Kind::Fn;
        let mut flags = 0u16;
        let mut recv = NO_STR;
        if self.p(k, b'(') {
            let close = self.skip_group(k);
            recv = self.recv_type(k + 1, if self.unclosed { close } else { close - 1 });
            kind = Kind::Method;
            flags |= F_HAS_SELF;
            k = close;
        }
        if k >= self.n || self.t[k].kind != T::Ident {
            return j + 1;
        }
        let name_i = k;
        if self.text(name_i) == b"_" {
            // `func _() {}`: a compile-time check, not a name
            let mut m = name_i + 1;
            while m < self.n && !self.p(m, b'{') && !self.recovery_point(m) {
                m += 1;
            }
            return if self.p(m, b'{') { self.skip_group(m) } else { m.max(j + 1) };
        }
        let Some(idx) = self.push(kind, flags, Some(name_i), j, NO_PARENT) else {
            return j + 1;
        };
        self.out.items[idx].extra = recv;
        k = name_i + 1;
        if self.p(k, b'[') {
            k = self.skip_group(k);
        }
        let params_at = k;
        if self.p(k, b'(') {
            k = self.skip_group(k);
        }
        // the name of a test: TestX(t *testing.T) and its relatives
        {
            let name = self.text(name_i);
            if (name.starts_with(b"Test") || name.starts_with(b"Benchmark") || name.starts_with(b"Fuzz")) && params_at < k {
                let params = &self.src[self.t[params_at].start as usize..self.t[k - 1].end as usize];
                if params.windows(8).any(|w| w == b"testing.") {
                    self.out.items[idx].flags |= F_TEST_FN;
                }
            }
        }
        // the results: a group, or a type up to the body or the end of the line
        let res_at = k;
        if k < self.n && self.t[k].line == self.t[k.saturating_sub(1)].line && !self.p(k, b'{') && !self.p(k, b';') {
            if self.p(k, b'(') {
                k = self.skip_group(k);
            } else {
                while k < self.n {
                    if self.p(k, b'{') {
                        let prev_is_type_kw = k > res_at && (self.kw(k - 1, b"interface") || self.kw(k - 1, b"struct"));
                        if prev_is_type_kw {
                            k = self.skip_group(k);
                            continue;
                        }
                        break;
                    }
                    if self.p(k, b';') {
                        break;
                    }
                    if k > res_at && self.t[k].line > self.t[k - 1].line && !self.continues(k - 1) {
                        break;
                    }
                    if self.is_open(k) {
                        k = self.skip_group(k);
                        continue;
                    }
                    k += 1;
                }
                let ret = self.type_base(res_at, k);
                if kind == Kind::Method {
                    self.out.items[idx].extra2 = ret;
                } else {
                    self.out.items[idx].extra = ret;
                }
            }
        }
        if self.p(k, b'{') {
            self.out.items[idx].flags |= F_HAS_BODY;
            let after = self.skip_group(k);
            if self.unclosed {
                self.out.items[idx].flags |= F_UNCLOSED;
            }
            self.finish(idx, after.saturating_sub(1).max(name_i), k);
            return after;
        }
        self.finish(idx, k.saturating_sub(1).max(name_i), k);
        k
    }

    /// The type name of a receiver in the tokens `a..b`: `Server` for `s *Server` and `Pair[K, V]`.
    fn recv_type(&mut self, a: usize, b: usize) -> u32 {
        let mut last = None;
        let mut m = a;
        while m < b && m < self.n {
            if self.t[m].kind == T::Ident {
                last = Some(m);
            } else if self.p(m, b'[') {
                break;
            }
            m += 1;
        }
        match last {
            Some(k) => self.name_id(k),
            None => NO_STR,
        }
    }

    /// The base name of the type in `a..b`: `Foo` for `*pkg.Foo[T]`, `[]` for `[]int`, `map` for `map[..]..`.
    fn type_base(&mut self, mut a: usize, b: usize) -> u32 {
        let b = b.min(self.n);
        while a < b && (self.p(a, b'*') || self.t[a].kind == T::DotDot) {
            a += 1;
        }
        if a >= b {
            return NO_STR;
        }
        if self.p(a, b'[') {
            return self.id(b"[]");
        }
        if self.t[a].kind != T::Ident {
            return NO_STR;
        }
        match self.text(a) {
            b"map" => return self.id(b"map"),
            b"chan" => return self.id(b"chan"),
            b"func" => return self.id(b"func"),
            b"interface" => return self.id(b"interface"),
            b"struct" => return self.id(b"struct"),
            _ => {}
        }
        let mut last = a;
        let mut m = a + 1;
        while m + 1 < b && self.p(m, b'.') && self.t[m + 1].kind == T::Ident {
            last = m + 1;
            m += 2;
        }
        self.name_id(last)
    }

    // ---- types ----

    fn type_decl(&mut self, j: usize) -> usize {
        let k = self.sc(j + 1);
        if self.p(k, b'(') {
            let after = self.skip_group(k);
            let inner_end = if self.unclosed { after } else { after - 1 };
            let mut m = k + 1;
            while m < inner_end {
                if self.t[m].kind == T::DocOuter {
                    m += 1;
                    continue;
                }
                let nm = self.type_spec(m, m, inner_end);
                m = if nm <= m { m + 1 } else { nm };
                if self.p(m, b';') {
                    m += 1;
                }
            }
            return after;
        }
        self.type_spec(j, k, self.n).max(j + 1)
    }

    /// One type spec whose name is at `name_i`. `first` is the token the item starts at (the
    /// `type` keyword of a single declaration, the name in a group). Returns the index after it.
    fn type_spec(&mut self, first: usize, name_i: usize, bound: usize) -> usize {
        if name_i >= self.n || self.t[name_i].kind != T::Ident {
            return name_i + 1;
        }
        if self.text(name_i) == b"_" {
            let e = self.spec_end(name_i + 1, bound);
            return e.max(name_i + 1);
        }
        let mut k = self.sc(name_i + 1);
        let mut tparams = false;
        if self.p(k, b'[') && k + 2 < self.n && self.t[k + 1].kind == T::Ident && !self.p(k + 2, b']') {
            tparams = true;
        }
        let tp_end = if tparams { self.skip_group(k) } else { k };
        k = self.sc(tp_end);
        let mut alias = false;
        if self.p(k, b'=') {
            alias = true;
            k = self.sc(k + 1);
        }
        let body_at = k;
        if self.kw(k, b"struct") && self.p(k + 1, b'{') && !alias {
            let Some(idx) = self.push(Kind::Struct, 0, Some(name_i), first, NO_PARENT) else {
                return self.spec_end(k, bound);
            };
            let open = k + 1;
            let after = self.skip_group(open);
            let closed = !self.unclosed;
            self.fields(open + 1, if closed { after - 1 } else { after }, idx as u32, false);
            self.out.items[idx].flags |= F_HAS_BODY | if closed { 0 } else { F_UNCLOSED };
            self.finish(idx, after.saturating_sub(1).max(name_i), open);
            return after;
        }
        if self.kw(k, b"interface") && self.p(k + 1, b'{') && !alias {
            let Some(idx) = self.push(Kind::Interface, 0, Some(name_i), first, NO_PARENT) else {
                return self.spec_end(k, bound);
            };
            let open = k + 1;
            let after = self.skip_group(open);
            let closed = !self.unclosed;
            self.fields(open + 1, if closed { after - 1 } else { after }, idx as u32, true);
            self.out.items[idx].flags |= F_HAS_BODY | if closed { 0 } else { F_UNCLOSED };
            self.finish(idx, after.saturating_sub(1).max(name_i), open);
            return after;
        }
        let e = self.spec_end(body_at, bound);
        let kind = if alias { Kind::TypeAlias } else { Kind::TypeDef };
        if let Some(idx) = self.push(kind, 0, Some(name_i), first, NO_PARENT) {
            let base = self.type_base(body_at, e);
            self.out.items[idx].extra = base;
            self.finish(idx, e.saturating_sub(1).max(name_i), body_at);
            let end = self.out.items[idx].end;
            self.out.items[idx].sig_end = end;
        }
        e.max(name_i + 1)
    }

    /// The fields of a struct (or the methods and embedded types of an interface) in `from..to`.
    fn fields(&mut self, from: usize, to: usize, parent: u32, iface: bool) {
        let mut j = from;
        while j < to {
            if self.item_cap_hit {
                return;
            }
            if self.t[j].kind == T::DocOuter || self.p(j, b';') {
                j += 1;
                continue;
            }
            let e = self.spec_end(j, to);
            let e = e.max(j + 1);
            self.field_decl(j, e, parent, iface);
            j = e;
        }
    }

    fn field_decl(&mut self, s: usize, e: usize, parent: u32, iface: bool) {
        // the tokens of the declaration without the comments
        let toks: Vec<usize> = (s..e.min(self.n)).filter(|k| self.t[*k].kind != T::DocOuter).collect();
        if toks.is_empty() {
            return;
        }
        let last = *toks.last().unwrap_or(&s);
        let first = toks[0];
        if iface {
            if self.t[first].kind == T::Ident && toks.len() > 1 && self.p(toks[1], b'(') {
                if let Some(idx) = self.push(Kind::IfaceMethod, 0, Some(first), first, parent) {
                    let close = self.skip_group(toks[1]);
                    let ret = if close < e { self.type_base(close, e) } else { NO_STR };
                    self.out.items[idx].extra2 = ret;
                    self.finish(idx, last, first);
                    let end = self.out.items[idx].end;
                    self.out.items[idx].sig_end = end;
                }
                return;
            }
            // an embedded interface: `io.Reader`, `Lister[T]`, `pkg.Queue[T]`, the type element `*T`;
            // unions and `~T` are not names
            let star = self.p(first, b'*');
            let names = if star { &toks[1..] } else { &toks[..] };
            if self.is_embedded_name(names) {
                self.embedded(names, parent);
            }
            return;
        }
        let f = self.t[first];
        if f.kind == T::Punct && f.ch == b'*' {
            self.embedded(&toks[1..], parent);
            return;
        }
        if f.kind != T::Ident {
            return;
        }
        // names: a, b, c Type
        let mut names = vec![first];
        let mut m = 1;
        while m + 1 < toks.len() && self.p(toks[m], b',') && self.t[toks[m + 1]].kind == T::Ident {
            names.push(toks[m + 1]);
            m += 2;
        }
        if names.len() == 1 {
            // embedded: `Foo`, `pkg.Foo`, `Foo "tag"`, `Foo[T]`
            let second = toks.get(1).copied();
            let embedded = match second {
                None => true,
                Some(k) if self.p(k, b'.') => true,
                Some(k) if self.t[k].kind == T::Str => true,
                Some(k) if self.p(k, b'[') => {
                    // `Foo[T]` is embedded when nothing but a tag follows the brackets
                    let close = self.skip_group(k);
                    let rest: Vec<&usize> = toks.iter().filter(|x| **x >= close).collect();
                    rest.is_empty() || (rest.len() == 1 && self.t[*rest[0]].kind == T::Str)
                }
                _ => false,
            };
            if embedded {
                self.embedded(&toks, parent);
                return;
            }
        }
        let type_from = toks.get(m).copied().unwrap_or(e);
        let base = self.type_base(type_from, e);
        for nk in names {
            if self.text(nk) == b"_" {
                continue;
            }
            if let Some(idx) = self.push(Kind::Field, 0, Some(nk), nk, parent) {
                self.out.items[idx].extra = base;
                self.finish(idx, last, nk);
                let end = self.out.items[idx].end;
                self.out.items[idx].sig_end = end;
            }
        }
    }

    /// `a.b.Type` or `a.b.Type[args]` and nothing else: the tokens of an embedded interface or type element.
    fn is_embedded_name(&mut self, toks: &[usize]) -> bool {
        let mut m = 0;
        while m < toks.len() && self.t[toks[m]].kind == T::Ident {
            if m + 1 < toks.len() && self.p(toks[m + 1], b'.') {
                m += 2;
            } else {
                m += 1;
                break;
            }
        }
        if m == 0 || m > toks.len() || self.t[toks[m - 1]].kind != T::Ident {
            return false;
        }
        if m == toks.len() {
            return true;
        }
        if !self.p(toks[m], b'[') {
            return false;
        }
        let close = self.skip_group(toks[m]);
        toks[m..].iter().all(|k| *k < close)
    }

    /// An embedded field: the tokens are `[*] a.b.Type [tag]`; the field is named by the last identifier.
    fn embedded(&mut self, toks: &[usize], parent: u32) {
        let mut name_tok = None;
        let mut m = 0;
        while m < toks.len() && self.t[toks[m]].kind == T::Ident {
            name_tok = Some(toks[m]);
            if m + 1 < toks.len() && self.p(toks[m + 1], b'.') {
                m += 2;
            } else {
                break;
            }
        }
        let Some(nk) = name_tok else { return };
        let last = *toks.last().unwrap_or(&nk);
        if let Some(idx) = self.push(Kind::Field, F_EMBEDDED, Some(nk), toks[0], parent) {
            let nm = self.out.items[idx].name;
            self.out.items[idx].extra = nm;
            self.finish(idx, last, nk);
            let end = self.out.items[idx].end;
            self.out.items[idx].sig_end = end;
        }
    }

    // ---- const and var ----

    fn value_decl(&mut self, j: usize, kind: Kind) -> usize {
        let k = self.sc(j + 1);
        if self.p(k, b'(') {
            let after = self.skip_group(k);
            let inner_end = if self.unclosed { after } else { after - 1 };
            let mut m = k + 1;
            while m < inner_end {
                if self.t[m].kind == T::DocOuter || self.p(m, b';') {
                    m += 1;
                    continue;
                }
                let e = self.spec_end(m, inner_end);
                self.value_spec(m, m, e, kind);
                m = if e <= m { m + 1 } else { e };
            }
            return after;
        }
        let e = self.spec_end(k, self.n);
        self.value_spec(j, k, e, kind);
        e.max(j + 1)
    }

    /// `a, b T = x, y`: one item for each name.
    fn value_spec(&mut self, first: usize, s: usize, e: usize, kind: Kind) {
        let toks: Vec<usize> = (s..e.min(self.n)).filter(|k| self.t[*k].kind != T::DocOuter).collect();
        let mut names: Vec<usize> = Vec::new();
        let mut m = 0;
        while m < toks.len() && self.t[toks[m]].kind == T::Ident {
            names.push(toks[m]);
            m += 1;
            if m < toks.len() && self.p(toks[m], b',') {
                m += 1;
            } else {
                break;
            }
        }
        if names.is_empty() {
            return;
        }
        // the type, when written: tokens up to `=`
        let mut te = m;
        while te < toks.len() && !self.p(toks[te], b'=') {
            te += 1;
        }
        let base = if m < te { self.type_base(toks[m], toks[te - 1] + 1) } else { NO_STR };
        let last = toks.last().copied().unwrap_or(s);
        let sig = if m < te { toks[m] } else { last };
        for (i, nk) in names.iter().enumerate() {
            if self.text(*nk) == b"_" {
                continue;
            }
            let f = if i == 0 { first } else { *nk };
            if let Some(idx) = self.push(kind, 0, Some(*nk), f, NO_PARENT) {
                self.out.items[idx].extra = base;
                self.finish(idx, last, sig);
                if m >= te {
                    // no type written: the signature is the name
                    let name_end = self.out.items[idx].name_start + self.out.items[idx].name_len as u32;
                    self.out.items[idx].sig_end = name_end;
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "scan_go_test.rs"]
mod tests;
