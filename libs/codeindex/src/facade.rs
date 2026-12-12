//! The query methods of `Index`. Each takes the text of the buffer, so the answer fits what the
//! user sees. Queries borrow the index (`&self`): they can run on any thread.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::index::Index;
use crate::limits::MAX_QUERY_RESULTS;
use crate::model::*;
use crate::qrust::{Def, Hit};
use crate::qsearch::{contains, fuzzy_score};
use crate::query::*;
use crate::tok::T;

/// What a text file read for a query looks like: the bytes of files other than the buffer.
/// The hits of one file: root, file, and (line, column) of each token.
type FileHits = (u32, u32, Vec<(u32, u32)>);

struct Texts<'a> {
    cur: &'a str,
    max: u64,
    cache: HashMap<(u32, u32), Option<Vec<u8>>>,
}

impl<'a> Texts<'a> {
    fn get(&mut self, v: &View, root: u32, file: u32) -> Option<&[u8]> {
        if v.is_cur(root, file) {
            return Some(self.cur.as_bytes());
        }
        let e = self.cache.entry((root, file)).or_insert_with(|| {
            if let Some(t) = v.ix.kept_text(root, file) {
                return Some(t.to_vec());
            }
            let p = v.file_path(root, file);
            read_capped(&p, self.max)
        });
        e.as_deref()
    }
}

fn cap(limit: usize, max: usize) -> usize {
    clamp_limit(limit, max)
}

impl Index {
    /// The text of the unsaved buffer behind a file of the index, when it was kept.
    pub(crate) fn kept_text(&self, root: u32, file: u32) -> Option<&[u8]> {
        self.roots.get(root as usize)?.files.get(file as usize)?.text.as_deref()
    }

    fn view<'a>(&'a self, path: &Path, text: &str) -> View<'a> {
        View::new(self, path, text)
    }

    /// The definitions the identifier at (`line`, `col`) names, best first. `exact` on a location
    /// says that scope and imports led there; without it only the name did.
    pub fn goto_definition(&self, path: &Path, line: u32, col: u32, text: &str) -> Vec<Location> {
        let v = self.view(path, text);
        let (hits, exact, _cx) = self.lookup_hits(&v, text, line, col);
        let mut out: Vec<Location> = Vec::new();
        for h in hits.iter().take(MAX_QUERY_RESULTS) {
            if let Some(l) = v.hit_location(h, exact) {
                if !out.contains(&l) {
                    out.push(l);
                }
            }
            if out.len() >= self.opts.max_results.max(1) {
                break;
            }
        }
        out
    }

    fn lookup_hits<'t>(&self, v: &View, text: &'t str, line: u32, col: u32) -> (Vec<Hit>, bool, Cx<'t>) {
        let off = offset_of(text, line, col);
        let cx = Cx::new(v.lang, text, off, &self.limits);
        let Some(ti) = cx.ti else { return (Vec::new(), false, cx) };
        let (hits, exact) = match v.lang {
            Lang::Rust => {
                let site = v.rust_site(off);
                v.rust_lookup(&cx, &site, ti)
            }
            Lang::Go => {
                let site = v.go_site(off);
                v.go_lookup(&cx, &site, ti)
            }
        };
        (hits, exact && !v.over_budget.get(), cx)
    }

    /// The signature and the doc comment of what is at the position.
    pub fn hover(&self, path: &Path, line: u32, col: u32, text: &str) -> Option<Hover> {
        let v = self.view(path, text);
        let (hits, _exact, _cx) = self.lookup_hits(&v, text, line, col);
        let h = hits.first()?;
        let mut texts = Texts { cur: text, max: self.limits.max_file_bytes, cache: HashMap::new() };
        match h {
            Hit::Local(l) => {
                let sig = if l.ty.is_empty() { l.name.clone() } else { format!("{}: {}", l.name, l.ty) };
                Some(Hover { signature: sig, doc: String::new(), kind: LocKind::Local, name: l.name.clone(), container: String::new(), path: path.to_path_buf(), line: l.line })
            }
            Hit::Def(Def::Item(g)) => {
                let it = *v.item(*g);
                let src = texts.get(&v, g.root, g.file)?;
                let a = it.start as usize;
                let b = (it.sig_end as usize).max(a).min(src.len());
                let sig = squeeze(&String::from_utf8_lossy(&src[a.min(src.len())..b]));
                let sig: String = sig.chars().take(600).collect();
                let doc: String = doc_text(src, it.doc_start, it.doc_end).chars().take(20_000).collect();
                let loc = v.location_of(*g, true);
                Some(Hover { signature: sig, doc, kind: loc.kind, name: loc.name, container: loc.container, path: loc.path, line: loc.line })
            }
            Hit::Def(d) => {
                let loc = v.hit_location(&Hit::Def(*d), true)?;
                let (root, file) = match d {
                    Def::Mod(r, n) => (*r, v.rust_meta(*r).mods[*n as usize].file),
                    Def::Item(_) => return None,
                };
                let s = v.scan(root, file);
                let src = texts.get(&v, root, file)?;
                let doc = doc_text(src, s.file_doc_start, s.file_doc_end);
                Some(Hover { signature: loc.container.clone(), doc, kind: loc.kind, name: loc.name, container: String::new(), path: loc.path, line: 0 })
            }
            Hit::Pkg(r, p) => {
                let loc = v.pkg_location(*r, *p, true)?;
                let pkg = &self.roots[*r as usize].go.packages[*p as usize];
                let fid = *pkg.files.first()?;
                let s = v.scan(*r, fid);
                let src = texts.get(&v, *r, fid)?;
                let doc = s.items.iter().find(|i| i.kind == Kind::Package).map(|i| doc_text(src, i.doc_start, i.doc_end)).unwrap_or_default();
                Some(Hover { signature: format!("package {} // {}", pkg.name, pkg.import_path), doc, kind: loc.kind, name: loc.name, container: String::new(), path: loc.path, line: loc.line })
            }
        }
    }

    /// The items of a file as a tree, in source order. The unsaved buffer, when the index has it.
    pub fn outline(&self, path: &Path) -> Vec<OutlineItem> {
        let Some(lang) = crate::index::lang_of_path(path) else { return Vec::new() };
        if let Some((ri, rel)) = self.locate(path) {
            if let Some(fid) = self.roots[ri].by_rel.get(&rel).copied() {
                let f = &self.roots[ri].files[fid as usize];
                if !f.removed {
                    let src = if f.overlay { f.text.clone() } else { read_capped(path, self.limits.max_file_bytes) };
                    return outline_of(&f.scan, src.as_deref());
                }
            }
        }
        match read_capped(path, self.limits.max_file_bytes) {
            Some(data) => self.outline_bytes(lang, &data),
            None => Vec::new(),
        }
    }

    /// The outline of `text`, scanned now (the signatures of the items are in it).
    pub fn outline_text(&self, path: &Path, text: &str) -> Vec<OutlineItem> {
        let Some(lang) = crate::index::lang_of_path(path) else { return Vec::new() };
        self.outline_bytes(lang, text.as_bytes())
    }

    fn outline_bytes(&self, lang: Lang, data: &[u8]) -> Vec<OutlineItem> {
        let scan = match lang {
            Lang::Rust => crate::scan_rust::scan_rust(data, &self.limits),
            Lang::Go => crate::scan_go::scan_go(data, &self.limits),
        };
        outline_of(&scan, Some(data))
    }

    /// Items of all roots whose name matches `query`, best first.
    pub fn symbols(&self, query: &str, limit: usize) -> Vec<Symbol> {
        let limit = cap(limit, self.opts.max_results);
        let q = query.trim().as_bytes();
        if q.is_empty() {
            return Vec::new();
        }
        let mut all: Vec<(u32, usize, usize)> = Vec::new();
        let mut total_items = 0usize;
        for (ri, r) in self.roots.iter().enumerate() {
            for (fi, f) in r.files.iter().enumerate() {
                if !f.removed {
                    all.push((0, ri, fi));
                    total_items += f.scan.items.len();
                }
            }
        }
        let threads = if total_items > 100_000 { self.opts.thread_count().clamp(1, 8) } else { 1 };
        let chunk = all.len().div_ceil(threads).max(1);
        let mut found: Vec<(u32, usize, usize, usize)> = Vec::new();
        let work = |part: &[(u32, usize, usize)]| -> Vec<(u32, usize, usize, usize)> {
            let mut local: Vec<(u32, usize, usize, usize)> = Vec::new();
            for (_, ri, fi) in part {
                let f = &self.roots[*ri].files[*fi];
                let s = &f.scan;
                let test_file = f.rel.ends_with("_test.go") || f.rel.ends_with("_test.rs");
                for (ii, it) in s.items.iter().enumerate() {
                    if matches!(it.kind, Kind::Field | Kind::Variant | Kind::ExternCrate | Kind::Package | Kind::Impl) || it.has(F_IN_BODY) || it.name == 0 {
                        continue;
                    }
                    let sc = fuzzy_score(s.strings.get(it.name), q);
                    if sc > 0 {
                        let sc = if it.has(F_CFG_TEST) || test_file { sc.saturating_sub(30) } else { sc };
                        local.push((sc, *ri, *fi, ii));
                        if local.len() > limit * 16 {
                            local.sort_by_key(|x| std::cmp::Reverse(x.0));
                            local.truncate(limit * 4);
                        }
                    }
                }
            }
            local
        };
        if threads <= 1 {
            found = work(&all);
        } else {
            let results: Vec<Vec<(u32, usize, usize, usize)>> = std::thread::scope(|sc| {
                let hs: Vec<_> = all.chunks(chunk).map(|part| sc.spawn(|| work(part))).collect();
                hs.into_iter().filter_map(|h| h.join().ok()).collect()
            });
            for r in results {
                found.extend(r);
            }
        }
        found.sort_by(|a, b| {
            let na = self.roots[a.1].files[a.2].scan.items[a.3].name_len;
            let nb = self.roots[b.1].files[b.2].scan.items[b.3].name_len;
            b.0.cmp(&a.0).then(na.cmp(&nb)).then((a.1, a.2, a.3).cmp(&(b.1, b.2, b.3)))
        });
        found.truncate(limit);
        found
            .into_iter()
            .map(|(sc, ri, fi, ii)| {
                let r = &self.roots[ri];
                let f = &r.files[fi];
                let it = &f.scan.items[ii];
                let g = GRef { root: ri as u32, file: fi as u32, item: ii as u32 };
                let v = ViewLite { ix: self };
                Symbol {
                    name: f.scan.strings.text(it.name),
                    kind: it.kind,
                    container: v.container(g),
                    path: r.path.join(&f.rel),
                    line: it.line,
                    column: it.name_col as u32,
                    score: sc,
                    test: it.has(F_CFG_TEST) || it.has(F_TEST_FN),
                }
            })
            .collect()
    }

    /// Where the name at the position is used, by token (comments and strings are not looked at).
    /// Only files that can see the definition are read, and of those only the files whose identifier
    /// filter (`bloom`) holds the name. The filter is the one of the index: a file that changed on disk
    /// since the last `update_file` is looked at as the index knows it. Other unsaved buffers are read
    /// from the text `update_file` was given (kept up to `MAX_OVERLAY_BYTES` per root).
    pub fn usages(&self, path: &Path, line: u32, col: u32, text: &str, limit: usize) -> Vec<Location> {
        let limit = cap(limit, self.opts.max_results);
        let v = self.view(path, text);
        let (hits, exact, cx) = self.lookup_hits(&v, text, line, col);
        let Some(ti) = cx.ti else { return Vec::new() };
        let name = cx.text(ti).to_string();
        let mut out: Vec<Location> = Vec::new();
        // a local: only its function
        if let Some(Hit::Local(l)) = hits.first() {
            let (site_fn, self_ty) = match v.lang {
                Lang::Rust => {
                    let s = v.rust_site(cx.off);
                    (s.fn_item, s.self_ty)
                }
                Lang::Go => (v.go_site(cx.off).fn_item, String::new()),
            };
            let _ = self_ty;
            if let Some(f) = site_fn {
                let it = v.cur.get().items[f as usize];
                let a = cx.tok_at(it.start);
                let b = cx.tok_at(it.end).min(cx.toks.len());
                for k in a..b {
                    if cx.toks[k].kind == T::Ident && cx.text(k) == l.name && !(k > 0 && cx.is_punct(k - 1, b'.')) {
                        out.push(Location { path: path.to_path_buf(), line: cx.toks[k].line, column: cx.toks[k].col as u32, end_line: cx.toks[k].line, kind: LocKind::Local, name: name.clone(), container: String::new(), exact: true });
                    }
                }
            }
            out.truncate(limit);
            return out;
        }
        let def: Option<GRef> = match hits.first() {
            Some(Hit::Def(Def::Item(g))) => Some(*g),
            _ => None,
        };
        let files = self.candidate_files(&v, def, exact, &name);
        // a name after a dot that the index does not define (a method of the standard library):
        // its uses are the same name after a dot, called or not as the cursor's is
        let unknown_member = def.is_none() && ti > 0 && cx.is_punct(ti - 1, b'.');
        let cursor_calls = cx.toks.get(ti + 1).map(|n| n.kind == T::Punct && n.ch == b'(').unwrap_or(false);
        let member = unknown_member || def.map(|g| !v.is_module_level(g) && v.lang == Lang::Rust || (v.lang == Lang::Go && matches!(v.item(g).kind, Kind::Method | Kind::Field | Kind::IfaceMethod))).unwrap_or(false);
        let dkind = def.map(|g| v.item(g).kind);
        let lang = v.lang;
        let limits = self.limits;
        let decl_start: Option<(u32, u32, u32)> = def.map(|g| (g.root, g.file, v.item(g).name_start));
        let scan_file = |root: u32, file: u32, src: &[u8]| -> Vec<(u32, u32)> {
            let mut res = Vec::new();
            if !contains(src, name.as_bytes()) {
                return res;
            }
            let toks = lex(lang, src, &limits);
            for (k, t) in toks.iter().enumerate() {
                if t.kind != T::Ident || &src[t.start as usize..t.end as usize] != name.as_bytes() {
                    continue;
                }
                let after_dot = k > 0 && toks[k - 1].kind == T::Punct && toks[k - 1].ch == b'.';
                let after_path = k > 0 && toks[k - 1].kind == T::PathSep;
                let is_decl = decl_start == Some((root, file, t.start));
                let ok = if is_decl {
                    true
                } else if member {
                    let next_is_call = toks.get(k + 1).map(|n| n.kind == T::Punct && n.ch == b'(' || n.kind == T::PathSep).unwrap_or(false);
                    let callable = match dkind {
                        Some(k) => matches!(k, Kind::Fn | Kind::Method | Kind::IfaceMethod),
                        None => cursor_calls,
                    };
                    if after_path {
                        true
                    } else if after_dot {
                        // a method is called, a field is not
                        if callable {
                            next_is_call
                        } else {
                            !next_is_call
                        }
                    } else {
                        false
                    }
                } else if lang == Lang::Rust {
                    !after_dot
                } else {
                    // Go: `pkg.Name` is a use of a package-level name; `x.Name` is a member
                    !after_dot || (k >= 2 && toks[k - 2].kind == T::Ident)
                };
                if ok {
                    res.push((t.line, t.col as u32));
                }
            }
            res
        };
        if v.cur_root.is_none() {
            // a buffer outside every root: only the buffer
            for (l, c) in scan_file(0, u32::MAX, text.as_bytes()) {
                out.push(Location { path: path.to_path_buf(), line: l, column: c, end_line: l, kind: dkind.map(LocKind::Item).unwrap_or(LocKind::Local), name: name.clone(), container: String::new(), exact });
            }
            out.truncate(limit);
            return out;
        }
        let mut jobs: Vec<(u32, u32)> = files;
        if v.cur_fid == u32::MAX {
            if let Some(r) = v.cur_root {
                jobs.push((r as u32, u32::MAX));
            }
        }
        jobs.sort();
        jobs.dedup();
        // a file whose identifier filter lacks the name is not read
        jobs.retain(|(r, fl)| {
            if *fl == u32::MAX || v.is_cur(*r, *fl) {
                return true;
            }
            match self.roots.get(*r as usize).and_then(|ro| ro.files.get(*fl as usize)) {
                Some(f) => crate::bloom::may_contain(&f.scan.bloom, name.as_bytes()),
                None => true,
            }
        });
        let here_dir = crate::cargo::parent_dir_of(&v.rel).to_string();
        jobs.sort_by_key(|(r, fl)| {
            if v.is_cur(*r, *fl) {
                0
            } else if v.cur_root == Some(*r as usize) && *fl != u32::MAX && crate::cargo::parent_dir_of(&self.roots[*r as usize].files[*fl as usize].rel) == here_dir {
                1
            } else if v.cur_root == Some(*r as usize) {
                2
            } else {
                3
            }
        });
        // the paths and the buffer are taken out of the view: threads must not share it
        let inputs: Vec<(u32, u32, PathBuf, bool)> = jobs.iter().map(|(r, fl)| (*r, *fl, v.file_path(*r, *fl), v.is_cur(*r, *fl))).collect();
        let max_bytes = self.limits.max_file_bytes;
        let read = |r: u32, fl: u32, p: &PathBuf, is_cur: bool| -> Option<Vec<u8>> {
            if is_cur {
                Some(text.as_bytes().to_vec())
            } else if let Some(t) = self.kept_text(r, fl) {
                Some(t.to_vec())
            } else {
                read_capped(p, max_bytes)
            }
        };
        // in batches: stop when the limit is reached; the nearest files come first
        let threads = self.opts.thread_count().clamp(1, 8);
        let batch = if inputs.len() > 24 { (threads * 8).max(8) } else { inputs.len().max(1) };
        let mut results: Vec<FileHits> = Vec::new();
        let mut counted = 0usize;
        for part in inputs.chunks(batch) {
            let mut got: Vec<FileHits> = if part.len() > 8 && threads > 1 {
                let chunk = part.len().div_ceil(threads).max(1);
                std::thread::scope(|sc| {
                    let hs: Vec<_> = part
                        .chunks(chunk)
                        .map(|sub| {
                            let scan_file = &scan_file;
                            let read = &read;
                            sc.spawn(move || {
                                let mut res = Vec::new();
                                for (r, fl, p, is_cur) in sub {
                                    if let Some(d) = read(*r, *fl, p, *is_cur) {
                                        let hits = scan_file(*r, *fl, &d);
                                        if !hits.is_empty() {
                                            res.push((*r, *fl, hits));
                                        }
                                    }
                                }
                                res
                            })
                        })
                        .collect();
                    hs.into_iter().filter_map(|h| h.join().ok()).flatten().collect()
                })
            } else {
                let mut res = Vec::new();
                for (r, fl, p, is_cur) in part {
                    if let Some(d) = read(*r, *fl, p, *is_cur) {
                        let hits = scan_file(*r, *fl, &d);
                        if !hits.is_empty() {
                            res.push((*r, *fl, hits));
                        }
                    }
                }
                res
            };
            counted += got.iter().map(|(_, _, h)| h.len()).sum::<usize>();
            results.append(&mut got);
            if counted >= limit {
                break;
            }
        }
        let order: HashMap<(u32, u32), usize> = inputs.iter().enumerate().map(|(i, x)| ((x.0, x.1), i)).collect();
        results.sort_by_key(|(r, f, _)| order.get(&(*r, *f)).copied().unwrap_or(usize::MAX));
        for (r, f, hs) in results {
            let p = v.file_path(r, f);
            for (l, c) in hs {
                out.push(Location { path: p.clone(), line: l, column: c, end_line: l, kind: dkind.map(LocKind::Item).unwrap_or(LocKind::Local), name: name.clone(), container: String::new(), exact });
                if out.len() >= limit {
                    return out;
                }
            }
        }
        out.truncate(limit);
        out
    }

    /// The files that can see the definition. Without a definition: the files of the buffer's root.
    fn candidate_files(&self, v: &View, def: Option<GRef>, _exact: bool, name: &str) -> Vec<(u32, u32)> {
        let cur_root = v.cur_root.unwrap_or(0) as u32;
        let all_of = |root: u32| -> Vec<(u32, u32)> {
            self.roots[root as usize].files.iter().enumerate().filter(|(_, f)| !f.removed && f.scan.lang == v.lang).map(|(i, _)| (root, i as u32)).collect()
        };
        let Some(g) = def else {
            return if (cur_root as usize) < self.roots.len() { all_of(cur_root) } else { Vec::new() };
        };
        if g.file == u32::MAX {
            return vec![(g.root, g.file)];
        }
        let it = *v.item(g);
        let mut out: Vec<(u32, u32)> = Vec::new();
        match v.lang {
            Lang::Rust => {
                let m = &self.roots[g.root as usize].rust;
                let node = m.file_node.get(g.file as usize).copied().unwrap_or(crate::cargo::NO_NODE);
                let crate_idx = m.crate_of_file(g.file);
                // private: the module and what is below it
                let private = it.vis == VIS_PRIVATE;
                if private && node != crate::cargo::NO_NODE {
                    for (fi, f) in self.roots[g.root as usize].files.iter().enumerate() {
                        if f.removed || f.scan.lang != Lang::Rust {
                            continue;
                        }
                        let mut n = m.file_node.get(fi).copied().unwrap_or(crate::cargo::NO_NODE);
                        let mut guard = 0;
                        while n != crate::cargo::NO_NODE && guard < 256 {
                            if n == node {
                                out.push((g.root, fi as u32));
                                break;
                            }
                            n = m.mods[n as usize].parent;
                            guard += 1;
                        }
                    }
                    if out.is_empty() {
                        out.push((g.root, g.file));
                    }
                    return out;
                }
                match crate_idx {
                    None => {
                        out.push((g.root, g.file));
                        // loose files: the same folder
                        let rel = &self.roots[g.root as usize].files[g.file as usize].rel;
                        let dir = crate::cargo::parent_dir_of(rel).to_string();
                        for (fi, f) in self.roots[g.root as usize].files.iter().enumerate() {
                            if !f.removed && f.scan.lang == Lang::Rust && crate::cargo::parent_dir_of(&f.rel) == dir {
                                out.push((g.root, fi as u32));
                            }
                        }
                    }
                    Some(ci) => {
                        let mut crates: Vec<(u32, u32)> = vec![(g.root, ci)];
                        if it.vis == VIS_PUB {
                            // the crates that depend on this one, transitively
                            let mut i = 0;
                            while i < crates.len() {
                                let (r0, c0) = crates[i];
                                for (r, root) in self.roots.iter().enumerate() {
                                    for (c, cr) in root.rust.crates.iter().enumerate() {
                                        if cr.deps.iter().any(|d| d.target == Some((r0, c0))) && !crates.contains(&(r as u32, c as u32)) {
                                            crates.push((r as u32, c as u32));
                                        }
                                    }
                                }
                                i += 1;
                                if crates.len() > 4096 {
                                    break;
                                }
                            }
                        }
                        for (r, c) in crates {
                            let rm = &self.roots[r as usize].rust;
                            for (fi, f) in self.roots[r as usize].files.iter().enumerate() {
                                if !f.removed && f.scan.lang == Lang::Rust && rm.crate_of_file(fi as u32) == Some(c) {
                                    out.push((r, fi as u32));
                                }
                            }
                        }
                    }
                }
            }
            Lang::Go => {
                let go = &self.roots[g.root as usize].go;
                let pkg = go.file_pkg.get(g.file as usize).copied().unwrap_or(crate::cargo::NO_NODE);
                if pkg == crate::cargo::NO_NODE {
                    return vec![(g.root, g.file)];
                }
                let p = &go.packages[pkg as usize];
                for f in &p.files {
                    out.push((g.root, *f));
                }
                if crate::scan_go::is_exported(name.as_bytes()) || matches!(it.kind, Kind::Method | Kind::Field) && crate::scan_go::is_exported(name.as_bytes()) {
                    // the files that import this package
                    let ip = p.import_path.clone();
                    for (r, root) in self.roots.iter().enumerate() {
                        for (fi, f) in root.files.iter().enumerate() {
                            if f.removed || f.scan.lang != Lang::Go {
                                continue;
                            }
                            let s = &f.scan;
                            if s.uses.iter().any(|u| s.strings.get(u.path) == ip.as_bytes()) {
                                out.push((r as u32, fi as u32));
                            }
                        }
                    }
                }
            }
        }
        out
    }

    /// Names that fit the position: locals, items in scope, module and package contents after
    /// `::` and `.`, members of a receiver whose type the code says.
    pub fn complete(&self, path: &Path, line: u32, col: u32, text: &str, limit: usize) -> Vec<Completion> {
        crate::qcomplete::complete(self, path, line, col, text, limit)
    }
}

/// Item names and containers without a buffer.
struct ViewLite<'a> {
    ix: &'a Index,
}

impl<'a> ViewLite<'a> {
    fn container(&self, g: GRef) -> String {
        let s = &self.ix.roots[g.root as usize].files[g.file as usize].scan;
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
        if parts.is_empty() && s.items[g.item as usize].kind == Kind::Method {
            return s.strings.text(s.items[g.item as usize].extra);
        }
        parts.join("::")
    }
}

fn outline_of(scan: &FileScan, src: Option<&[u8]>) -> Vec<OutlineItem> {
    let mut out = Vec::new();
    let mut depth_of: Vec<u32> = vec![0; scan.items.len()];
    for (i, it) in scan.items.iter().enumerate() {
        if it.has(F_IN_BODY) {
            continue;
        }
        let d = if it.parent == NO_PARENT { 0 } else { depth_of[it.parent as usize] + 1 };
        depth_of[i] = d;
        let name = match it.kind {
            Kind::Impl => {
                let ty = scan.strings.text(it.extra);
                if it.has(F_TRAIT_IMPL) {
                    format!("impl {} for {}", scan.strings.text(it.extra2), ty)
                } else {
                    format!("impl {}", ty)
                }
            }
            _ => scan.strings.text(it.name),
        };
        let detail = match src {
            Some(s) if (it.start as usize) <= (it.sig_end as usize) && (it.sig_end as usize) <= s.len() => {
                let t = squeeze(&String::from_utf8_lossy(&s[it.start as usize..it.sig_end as usize]));
                t.chars().take(200).collect()
            }
            _ => String::new(),
        };
        out.push(OutlineItem { name, kind: it.kind, depth: d, line: it.line, end_line: it.line_end, column: it.name_col as u32, vis: it.vis, flags: it.flags, detail });
    }
    out
}
