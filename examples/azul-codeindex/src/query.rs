//! The queries of the index. Everything is name based: a position gives an identifier, the
//! identifier is looked up through the module tree and the imports of its file, and what the code
//! does not say in a few tokens stays unknown. A query takes the text of the buffer and scans it
//! again when the index does not have exactly that text, so the answer always fits the buffer.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::hash::hash64;
use crate::index::{name_key, Index};
use crate::limits::MAX_QUERY_RESULTS;
use crate::locals::{locals_for, Local};
use crate::model::*;
use crate::tok::{Tok, T};

/// A place in a file. `line` is 0-based, `column` a byte offset in the line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    pub path: PathBuf,
    pub line: u32,
    pub column: u32,
    pub end_line: u32,
    pub kind: LocKind,
    pub name: String,
    /// The item this one sits in: `Server` for a method of `impl Server`, `a::b` for a module path.
    pub container: String,
    /// True when scope and imports led here; false when the name alone did.
    pub exact: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocKind {
    Item(Kind),
    /// A local binding or parameter.
    Local,
    /// A module, crate root or package (the start of its file).
    Module,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    pub kind: Kind,
    pub container: String,
    pub path: PathBuf,
    pub line: u32,
    pub column: u32,
    /// Higher is better: 400s exact, 300s prefix, 200s camel-case initials, 150s substring, 100s subsequence.
    pub score: u32,
    pub test: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineItem {
    pub name: String,
    pub kind: Kind,
    pub depth: u32,
    pub line: u32,
    pub end_line: u32,
    pub column: u32,
    pub vis: u8,
    pub flags: u16,
    /// The signature up to the body, as written (one line, whitespace squeezed).
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hover {
    pub signature: String,
    /// The doc comment without its markers.
    pub doc: String,
    pub kind: LocKind,
    pub name: String,
    pub container: String,
    pub path: PathBuf,
    pub line: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompletionKind {
    Item(Kind),
    Local,
    Module,
    Crate,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    pub label: String,
    pub kind: CompletionKind,
    /// The signature or the type, when known.
    pub detail: String,
    /// The item it comes from (`Foo` for a method).
    pub container: String,
    /// Higher first.
    pub score: u32,
}

/// An item of any file of any root.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct GRef {
    pub root: u32,
    pub file: u32,
    pub item: u32,
}

pub(crate) enum CurScan<'a> {
    Indexed(&'a FileScan),
    Fresh(Box<FileScan>),
}

impl<'a> CurScan<'a> {
    pub fn get(&self) -> &FileScan {
        match self {
            CurScan::Indexed(s) => s,
            CurScan::Fresh(s) => s,
        }
    }
}

/// The name lookups of one query: (root, module, name hash) to the answer, `None` while in progress.
pub(crate) type Memo = HashMap<(u32, u32, u64), Option<Vec<crate::qrust::Def>>>;

/// The index seen from one buffer: the buffer's own scan replaces the index's scan of that file.
pub(crate) struct View<'a> {
    pub ix: &'a Index,
    pub lang: Lang,
    /// The root and file number of the buffer. `file` is `u32::MAX` when the index does not know the file.
    pub cur_root: Option<usize>,
    pub cur_fid: u32,
    pub cur: CurScan<'a>,
    /// The scan of the buffer differs from the indexed scan (or there is none).
    pub fresh: bool,
    pub path: PathBuf,
    pub rel: String,
    /// Name lookups of this query by (root, module, name hash); `None` marks one in progress (a cycle).
    pub memo: RefCell<Memo>,
    /// The lookups of this query that were not answered from `memo`: the work budget.
    pub steps: Cell<u32>,
    /// Set when a lookup was refused because the budget was used up: the answer is not complete,
    /// so the locations say `exact: false`.
    pub over_budget: Cell<bool>,
}

pub(crate) struct Cx<'t> {
    pub src: &'t [u8],
    pub toks: Vec<Tok>,
    pub off: usize,
    /// The identifier token at the cursor (or the one the cursor touches), if any.
    pub ti: Option<usize>,
    /// The index of the first token that starts at or after the cursor.
    pub after: usize,
}

pub(crate) fn line_start_offset(text: &str, line: u32) -> Option<usize> {
    if line == 0 {
        return Some(0);
    }
    let mut seen = 0u32;
    for (i, b) in text.bytes().enumerate() {
        if b == b'\n' {
            seen += 1;
            if seen == line {
                return Some(i + 1);
            }
        }
    }
    None
}

/// The byte offset of (`line`, `col`) in `text`; the column is cut to the end of the line.
pub fn offset_of(text: &str, line: u32, col: u32) -> usize {
    let Some(ls) = line_start_offset(text, line) else { return text.len() };
    let rest = &text.as_bytes()[ls..];
    let le = rest.iter().position(|b| *b == b'\n').unwrap_or(rest.len());
    let mut off = ls + (col as usize).min(le);
    while off > ls && !text.is_char_boundary(off) {
        off -= 1;
    }
    off
}

pub(crate) fn squeeze(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut sp = false;
    for c in s.chars() {
        if c.is_whitespace() {
            sp = true;
        } else {
            if sp && !out.is_empty() {
                out.push(' ');
            }
            sp = false;
            out.push(c);
        }
    }
    out
}

/// The doc comment text of bytes `a..b` without `///`, `//!`, `/** */` markers.
pub(crate) fn doc_text(src: &[u8], a: u32, b: u32) -> String {
    if b <= a || b as usize > src.len() {
        return String::new();
    }
    let raw = String::from_utf8_lossy(&src[a as usize..b as usize]).to_string();
    let mut out: Vec<String> = Vec::new();
    for line in raw.lines() {
        let t = line.trim_start();
        let t = t.strip_prefix("///").or_else(|| t.strip_prefix("//!")).or_else(|| t.strip_prefix("//")).unwrap_or(t);
        let t = t.strip_prefix("/**").or_else(|| t.strip_prefix("/*!")).or_else(|| t.strip_prefix("/*")).unwrap_or(t);
        let t = t.trim_end().trim_end_matches("*/").trim_end();
        let t = t.strip_prefix(' ').unwrap_or(t);
        let t = if t.trim_start().starts_with("* ") { t.trim_start().trim_start_matches("* ") } else { t };
        out.push(t.to_string());
    }
    while out.last().map(|s| s.is_empty()).unwrap_or(false) {
        out.pop();
    }
    while out.first().map(|s| s.is_empty()).unwrap_or(false) {
        out.remove(0);
    }
    out.join("\n")
}

impl<'a> View<'a> {
    pub fn new(ix: &'a Index, path: &Path, text: &str) -> View<'a> {
        let lang = crate::index::lang_of_path(path).unwrap_or(Lang::Rust);
        let loc = ix.locate(path);
        let mut v = View {
            ix,
            lang,
            cur_root: None,
            cur_fid: u32::MAX,
            cur: CurScan::Fresh(Box::new(FileScan::new(lang))),
            fresh: true,
            path: path.to_path_buf(),
            rel: String::new(),
            memo: RefCell::new(HashMap::new()),
            steps: Cell::new(0),
            over_budget: Cell::new(false),
        };
        let h = hash64(text.as_bytes(), 0);
        if let Some((ri, rel)) = loc {
            v.cur_root = Some(ri);
            v.rel = rel.clone();
            if let Some(fid) = ix.roots[ri].by_rel.get(&rel).copied() {
                let f = &ix.roots[ri].files[fid as usize];
                if !f.removed {
                    v.cur_fid = fid;
                    if f.hash == h && f.scan.lang == lang {
                        v.cur = CurScan::Indexed(&f.scan);
                        v.fresh = false;
                        return v;
                    }
                }
            }
        }
        let mut scan = match lang {
            Lang::Rust => crate::scan_rust::scan_rust(text.as_bytes(), &ix.limits),
            Lang::Go => crate::scan_go::scan_go(text.as_bytes(), &ix.limits),
        };
        scan.strings.drop_table();
        v.cur = CurScan::Fresh(Box::new(scan));
        v
    }

    pub fn is_cur(&self, root: u32, file: u32) -> bool {
        self.cur_root == Some(root as usize) && self.cur_fid == file
    }

    pub fn scan(&self, root: u32, file: u32) -> &FileScan {
        if self.is_cur(root, file) {
            self.cur.get()
        } else {
            &self.ix.roots[root as usize].files[file as usize].scan
        }
    }

    pub fn item(&self, g: GRef) -> &Item {
        &self.scan(g.root, g.file).items[g.item as usize]
    }

    pub fn name(&self, g: GRef) -> &str {
        let s = self.scan(g.root, g.file);
        s.strings.str(s.items[g.item as usize].name)
    }

    pub fn extra(&self, g: GRef) -> &str {
        let s = self.scan(g.root, g.file);
        s.strings.str(s.items[g.item as usize].extra)
    }

    pub fn file_path(&self, root: u32, file: u32) -> PathBuf {
        if self.is_cur(root, file) {
            return self.path.clone();
        }
        let r = &self.ix.roots[root as usize];
        r.path.join(&r.files[file as usize].rel)
    }

    /// The items named `name` in one root, the buffer's fresh items included.
    pub fn by_name_in(&self, root: u32, name: &str, out: &mut Vec<GRef>) {
        let key = name_key(name.as_bytes());
        let r = &self.ix.roots[root as usize];
        if let Some(v) = r.by_name.get(&key) {
            for x in v {
                if self.fresh && self.is_cur(root, x.file) {
                    continue;
                }
                let s = &r.files[x.file as usize].scan;
                if s.strings.get(s.items[x.item as usize].name) == name.as_bytes() {
                    out.push(GRef { root, file: x.file, item: x.item });
                }
            }
        }
        if self.fresh && self.cur_root == Some(root as usize) {
            let s = self.cur.get();
            for (i, it) in s.items.iter().enumerate() {
                if it.kind != Kind::Impl && it.name != 0 && s.strings.get(it.name) == name.as_bytes() {
                    out.push(GRef { root, file: self.cur_fid, item: i as u32 });
                }
            }
        }
    }

    pub fn by_name_all(&self, name: &str) -> Vec<GRef> {
        let mut out = Vec::new();
        for r in 0..self.ix.roots.len() as u32 {
            self.by_name_in(r, name, &mut out);
        }
        out
    }

    /// The impl blocks whose self type is `ty`, in every root.
    pub fn impls_of(&self, ty: &str) -> Vec<GRef> {
        let key = name_key(ty.as_bytes());
        let mut out = Vec::new();
        for (ri, r) in self.ix.roots.iter().enumerate() {
            let ri = ri as u32;
            if let Some(v) = r.impls.get(&key) {
                for x in v {
                    if self.fresh && self.is_cur(ri, x.file) {
                        continue;
                    }
                    let s = &r.files[x.file as usize].scan;
                    if s.strings.get(s.items[x.item as usize].extra) == ty.as_bytes() {
                        out.push(GRef { root: ri, file: x.file, item: x.item });
                    }
                }
            }
            if self.fresh && self.cur_root == Some(ri as usize) {
                let s = self.cur.get();
                for (i, it) in s.items.iter().enumerate() {
                    if it.kind == Kind::Impl && it.extra != 0 && s.strings.get(it.extra) == ty.as_bytes() {
                        out.push(GRef { root: ri, file: self.cur_fid, item: i as u32 });
                    }
                }
            }
        }
        out
    }

    /// The items directly inside item `g` (fields, variants, methods, items of a trait or impl).
    pub fn children(&self, g: GRef) -> Vec<u32> {
        let s = self.scan(g.root, g.file);
        let me = &s.items[g.item as usize];
        let mut out = Vec::new();
        let mut j = g.item as usize + 1;
        while j < s.items.len() && s.items[j].start < me.end.max(me.start + 1) {
            if s.items[j].parent == g.item {
                out.push(j as u32);
            }
            j += 1;
        }
        out
    }

    pub fn container_of(&self, g: GRef) -> String {
        let s = self.scan(g.root, g.file);
        let mut parts: Vec<String> = Vec::new();
        let mut p = s.items[g.item as usize].parent;
        let mut guard = 0;
        while p != NO_PARENT && guard < 8 {
            let it = &s.items[p as usize];
            let n = if it.kind == Kind::Impl { s.strings.text(it.extra) } else { s.strings.text(it.name) };
            if !n.is_empty() {
                parts.push(n);
            }
            p = it.parent;
            guard += 1;
        }
        parts.reverse();
        if parts.is_empty() && s.lang == Lang::Go {
            let it = &s.items[g.item as usize];
            if it.kind == Kind::Method {
                return s.strings.text(it.extra);
            }
        }
        parts.join("::")
    }

    pub fn location_of(&self, g: GRef, exact: bool) -> Location {
        let s = self.scan(g.root, g.file);
        let it = &s.items[g.item as usize];
        let line_end = it.line_end;
        Location {
            path: self.file_path(g.root, g.file),
            line: self.name_line(g),
            column: it.name_col as u32,
            end_line: line_end,
            kind: LocKind::Item(it.kind),
            name: s.strings.text(it.name),
            container: self.container_of(g),
            exact,
        }
    }

    /// The line of the name (the item may start on an earlier line, at its attributes).
    pub fn name_line(&self, g: GRef) -> u32 {
        // `Item::line` is the line of `start`; the name is on that line unless the signature starts
        // with a long visibility or the item is a Go method; the column says it.
        self.scan(g.root, g.file).items[g.item as usize].line
    }
}

pub(crate) fn lex(lang: Lang, src: &[u8], lim: &crate::limits::Limits) -> Vec<Tok> {
    let mut toks = Vec::new();
    match lang {
        Lang::Rust => {
            crate::lex_rust::lex_rust(src, lim, &mut toks);
        }
        Lang::Go => {
            crate::lex_go::lex_go(src, lim, &mut toks);
        }
    }
    toks
}

impl<'t> Cx<'t> {
    pub fn new(lang: Lang, text: &'t str, off: usize, lim: &crate::limits::Limits) -> Cx<'t> {
        let src = text.as_bytes();
        let toks = lex(lang, src, lim);
        let after = toks.partition_point(|t| (t.start as usize) < off);
        let mut ti = None;
        // the token that contains the cursor, or ends exactly at it
        let k = toks.partition_point(|t| (t.end as usize) < off);
        for (j, t) in toks.iter().enumerate().take(k + 2).skip(k) {
            if t.kind == T::Ident && (t.start as usize) <= off && off <= t.end as usize {
                ti = Some(j);
                break;
            }
        }
        Cx { src, toks, off, ti, after }
    }

    pub fn text(&self, i: usize) -> &str {
        let t = &self.toks[i];
        std::str::from_utf8(&self.src[t.start as usize..t.end as usize]).unwrap_or("")
    }

    /// The cursor is inside a `//` comment or an unclosed `/* */` comment (the lexer drops them,
    /// so the gap between the tokens is read).
    pub fn in_comment(&self) -> bool {
        let k = self.toks.partition_point(|t| (t.end as usize) <= self.off);
        let gap_start = if k == 0 { 0 } else { self.toks[k - 1].end as usize };
        let gap = &self.src[gap_start.min(self.off)..self.off];
        let mut i = 0;
        while i + 1 < gap.len() {
            if gap[i] == b'/' && gap[i + 1] == b'/' {
                return !gap[i..].contains(&b'\n');
            }
            if gap[i] == b'/' && gap[i + 1] == b'*' {
                let mut j = i + 2;
                let mut closed = false;
                while j + 1 < gap.len() {
                    if gap[j] == b'*' && gap[j + 1] == b'/' {
                        closed = true;
                        break;
                    }
                    j += 1;
                }
                if !closed {
                    return true;
                }
                i = j + 2;
                continue;
            }
            i += 1;
        }
        false
    }

    pub fn is_punct(&self, i: usize, ch: u8) -> bool {
        self.toks.get(i).map(|t| t.kind == T::Punct && t.ch == ch).unwrap_or(false)
    }

    /// The token index at or after byte `off`.
    pub fn tok_at(&self, off: u32) -> usize {
        self.toks.partition_point(|t| t.start < off)
    }
}

/// Reads a file the index looked at, unless it grew over the size cap since.
pub(crate) fn read_capped(p: &Path, max: u64) -> Option<Vec<u8>> {
    let m = std::fs::metadata(p).ok()?;
    if m.len() > max {
        return None;
    }
    std::fs::read(p).ok()
}

/// Reads up to `len` bytes of a file from `start`: the signature of an item, not the whole file.
pub(crate) fn read_range(p: &Path, start: u64, len: u64) -> Option<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(p).ok()?;
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::new();
    f.take(len).read_to_end(&mut buf).ok()?;
    Some(buf)
}

pub(crate) fn clamp_limit(limit: usize, opt: usize) -> usize {
    limit.min(opt.max(1)).min(MAX_QUERY_RESULTS)
}

/// Locals of the function that holds the cursor, from the token range of the function.
pub(crate) fn fn_locals(v: &View, cx: &Cx, fn_item: &Item, self_ty: &str) -> Vec<Local> {
    let a = cx.tok_at(fn_item.start);
    let b = cx.tok_at(fn_item.end.max(fn_item.start));
    let b = if b <= a { cx.toks.len().min(a + 1) } else { b.min(cx.toks.len()) };
    locals_for(v.lang, cx.src, &cx.toks, a, b, self_ty)
}

#[cfg(test)]
#[path = "query_test.rs"]
mod tests;
