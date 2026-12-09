//! Completion: names that fit the position. Locals, the items of the module and of the package,
//! imports, the contents of a module or package after `::` or `.`, and the members of a receiver
//! whose type the code says. When the type is unknown, the member names of the whole index that
//! match the prefix, ranked by how often the buffer uses them.

use std::collections::HashMap;
use std::path::Path;

use crate::cargo::NO_NODE;
use crate::index::Index;
use crate::locals::Local;
use crate::model::*;
use crate::qgo::GoSite;
use crate::qrust::Def;
use crate::qsearch::fuzzy_score;
use crate::query::*;
use crate::scan_go::is_exported;
use crate::tok::T;

/// The most bytes read for the detail of one candidate.
const SIG_READ_BYTES: usize = 4096;

/// `src[a..b]`, cut to the length of `src`.
fn clip(src: &[u8], a: usize, b: usize) -> Vec<u8> {
    let a = a.min(src.len());
    let b = b.clamp(a, src.len());
    src[a..b].to_vec()
}

struct Cand {
    label: String,
    kind: CompletionKind,
    container: String,
    item: Option<GRef>,
    boost: u32,
}

fn push(out: &mut Vec<Cand>, label: String, kind: CompletionKind, container: String, item: Option<GRef>, boost: u32) {
    out.push(Cand { label, kind, container, item, boost });
}

fn local_cand(l: &Local, out: &mut Vec<Cand>) {
    push(out, l.name.clone(), CompletionKind::Local, l.ty.clone(), None, 100);
}

impl<'a> View<'a> {
    /// The names a Rust module offers: its items, its child modules, its `use` bindings, and what its globs bring.
    fn rust_module_names(&self, root: u32, node: u32, depth: u8, out: &mut Vec<Cand>) {
        if node == NO_NODE || depth > 2 || out.len() > 20_000 {
            return;
        }
        let m = self.rust_meta(root);
        let n = &m.mods[node as usize];
        for (name, _) in &n.children {
            push(out, name.clone(), CompletionKind::Module, String::new(), None, 0);
        }
        let s = self.scan(root, n.file);
        for (i, it) in s.items.iter().enumerate() {
            if it.parent != n.scope_item || matches!(it.kind, Kind::Field | Kind::Variant | Kind::Impl | Kind::ExternCrate) || it.name == 0 {
                continue;
            }
            if it.kind == Kind::Mod && n.children.iter().any(|(c, _)| s.strings.get(it.name) == c.as_bytes()) {
                continue;
            }
            push(out, s.strings.text(it.name), CompletionKind::Item(it.kind), String::new(), Some(GRef { root, file: n.file, item: i as u32 }), 0);
        }
        for u in &s.uses {
            if u.parent != n.scope_item {
                continue;
            }
            if u.flags & U_GLOB != 0 {
                let mut defs = Vec::new();
                self.resolve_use_path(root, node, &s.strings.text(u.path), 1, &mut defs);
                for d in defs {
                    match d {
                        Def::Mod(r, nn) if (r, nn) != (root, node) => self.rust_module_names(r, nn, depth + 1, out),
                        Def::Mod(..) => {}
                        Def::Item(g) => self.rust_assoc_names(g, out),
                    }
                }
            } else if u.alias != 0 {
                let label = s.strings.text(u.alias);
                if label != "_" {
                    push(out, label, CompletionKind::Module, String::new(), None, 0);
                }
            }
        }
    }

    /// What `Type::` offers: variants, associated functions and consts of its impls, trait items.
    fn rust_assoc_names(&self, g: GRef, out: &mut Vec<Cand>) {
        let s = self.scan(g.root, g.file);
        let it = s.items[g.item as usize];
        let tname = s.strings.text(it.name);
        for c in self.children(g) {
            let ci = &s.items[c as usize];
            let ok = match it.kind {
                Kind::Enum => ci.kind == Kind::Variant,
                Kind::Trait => true,
                _ => false,
            };
            if ok {
                push(out, s.strings.text(ci.name), CompletionKind::Item(ci.kind), tname.clone(), Some(GRef { root: g.root, file: g.file, item: c }), 0);
            }
        }
        if it.kind == Kind::Trait {
            return;
        }
        for imp in self.impls_of(&tname) {
            let isc = self.scan(imp.root, imp.file);
            for c in self.children(imp) {
                let ci = &isc.items[c as usize];
                if matches!(ci.kind, Kind::Fn | Kind::Const | Kind::TypeAlias) && ci.name != 0 {
                    push(out, isc.strings.text(ci.name), CompletionKind::Item(ci.kind), tname.clone(), Some(GRef { root: imp.root, file: imp.file, item: c }), 0);
                }
            }
            let imp_it = self.item(imp);
            if imp_it.has(F_TRAIT_IMPL) {
                let tr = isc.strings.text(imp_it.extra2);
                for tg in self.by_name_all(&tr).into_iter().filter(|x| self.item(*x).kind == Kind::Trait) {
                    let ts = self.scan(tg.root, tg.file);
                    for c in self.children(tg) {
                        let ci = &ts.items[c as usize];
                        if matches!(ci.kind, Kind::Fn | Kind::Const | Kind::TypeAlias) && ci.name != 0 {
                            push(out, ts.strings.text(ci.name), CompletionKind::Item(ci.kind), tr.clone(), Some(GRef { root: tg.root, file: tg.file, item: c }), 0);
                        }
                    }
                }
            }
        }
    }

    /// What `value.` offers for a type: fields, and methods (functions with a receiver).
    fn member_names(&self, ty: &str, out: &mut Vec<Cand>) {
        let mut gs = Vec::new();
        match self.lang {
            Lang::Rust => self.all_members_of(ty, &mut gs),
            Lang::Go => {
                let types: Vec<GRef> = self.by_name_all(ty).into_iter().filter(|g| self.item(*g).kind.is_type()).collect();
                // a bare type name is the one of the package of the buffer, when that package has it
                let here = crate::cargo::parent_dir_of(&self.rel).to_string();
                let same: Vec<GRef> = types.iter().copied().filter(|t| Some(t.root as usize) == self.cur_root && crate::cargo::parent_dir_of(&self.rel_of(t.root, t.file)) == here).collect();
                let types = if same.is_empty() { types } else { same };
                let mut seen_pkgs: Vec<(u32, u32)> = Vec::new();
                for t in types {
                    for c in self.children(t) {
                        gs.push(GRef { root: t.root, file: t.file, item: c });
                    }
                    // the methods are in the files of the package of the type: each package once
                    let go = &self.ix.roots[t.root as usize].go;
                    let pkg = go.file_pkg.get(t.file as usize).copied().unwrap_or(crate::cargo::NO_NODE);
                    let files: Vec<u32> = if pkg == crate::cargo::NO_NODE { vec![t.file] } else { go.packages[pkg as usize].files.clone() };
                    if pkg != crate::cargo::NO_NODE {
                        if seen_pkgs.contains(&(t.root, pkg)) {
                            continue;
                        }
                        seen_pkgs.push((t.root, pkg));
                    }
                    for fi in files {
                        let Some(f) = self.ix.roots[t.root as usize].files.get(fi as usize) else { continue };
                        if f.removed || f.scan.lang != Lang::Go {
                            continue;
                        }
                        for (ii, it) in f.scan.items.iter().enumerate() {
                            if it.kind == Kind::Method && f.scan.strings.get(it.extra) == ty.as_bytes() {
                                gs.push(GRef { root: t.root, file: fi, item: ii as u32 });
                            }
                        }
                    }
                }
            }
        }
        let here = crate::cargo::parent_dir_of(&self.rel).to_string();
        for g in gs {
            let it = self.item(g);
            if self.lang == Lang::Go && !is_exported(self.scan(g.root, g.file).strings.get(it.name)) && crate::cargo::parent_dir_of(&self.rel_of(g.root, g.file)) != here {
                continue;
            }
            let ok = match self.lang {
                Lang::Rust => it.kind == Kind::Field || (it.kind == Kind::Fn && it.has(F_HAS_SELF)),
                Lang::Go => matches!(it.kind, Kind::Field | Kind::Method | Kind::IfaceMethod),
            };
            if ok && it.name != 0 {
                push(out, self.name(g).to_string(), CompletionKind::Item(it.kind), ty.to_string(), Some(g), 0);
            }
        }
    }

    /// Member names from the whole index that match `prefix`, when the receiver type is unknown.
    fn member_names_anywhere(&self, prefix: &str, cx: &Cx, out: &mut Vec<Cand>) {
        // how often the buffer uses a member name after a dot
        let mut used: HashMap<String, u32> = HashMap::new();
        for k in 1..cx.toks.len() {
            if cx.toks[k].kind == T::Ident && cx.is_punct(k - 1, b'.') {
                *used.entry(cx.text(k).to_string()).or_insert(0) += 1;
            }
        }
        let q = prefix.as_bytes();
        if q.len() < 2 && used.is_empty() {
            return;
        }
        for (name, n) in &used {
            if q.is_empty() || fuzzy_score(name.as_bytes(), q) > 0 {
                let g = self.by_name_all(name).into_iter().find(|g| {
                    let it = self.item(*g);
                    it.kind == Kind::Field || (it.kind == Kind::Fn && it.parent != NO_PARENT) || it.kind == Kind::Method || it.kind == Kind::IfaceMethod
                });
                if let Some(g) = g {
                    push(out, name.clone(), CompletionKind::Item(self.item(g).kind), self.container_of(g), Some(g), 20 + (*n).min(30));
                }
            }
        }
        if q.len() >= 2 {
            // every member name of the index that matches: in parallel over the files
            let mut all: Vec<(usize, usize)> = Vec::new();
            let mut total_items = 0usize;
            for (ri, r) in self.ix.roots.iter().enumerate() {
                for (fi, f) in r.files.iter().enumerate() {
                    if !f.removed && f.scan.lang == self.lang {
                        all.push((ri, fi));
                        total_items += f.scan.items.len();
                    }
                }
            }
            let threads = if total_items > 100_000 { self.ix.opts.thread_count().clamp(1, 8) } else { 1 };
            let chunk = all.len().div_ceil(threads).max(1);
            let work = |part: &[(usize, usize)]| -> Vec<(usize, usize, usize)> {
                let mut found = Vec::new();
                for (ri, fi) in part {
                    let f = &self.ix.roots[*ri].files[*fi];
                    for (ii, it) in f.scan.items.iter().enumerate() {
                        let member = it.kind == Kind::Field || it.kind == Kind::Method || it.kind == Kind::IfaceMethod || (it.kind == Kind::Fn && it.parent != NO_PARENT && it.has(F_HAS_SELF));
                        if !member || it.name == 0 || it.has(F_IN_BODY) {
                            continue;
                        }
                        if fuzzy_score(f.scan.strings.get(it.name), q) >= 200 {
                            found.push((*ri, *fi, ii));
                            if found.len() > 2000 {
                                return found;
                            }
                        }
                    }
                }
                found
            };
            let found: Vec<(usize, usize, usize)> = if threads <= 1 {
                work(&all)
            } else {
                std::thread::scope(|sc| {
                    let hs: Vec<_> = all.chunks(chunk).map(|part| sc.spawn(|| work(part))).collect();
                    hs.into_iter().filter_map(|h| h.join().ok()).flatten().collect()
                })
            };
            for (ri, fi, ii) in found.into_iter().take(4000) {
                let f = &self.ix.roots[ri].files[fi];
                let it = &f.scan.items[ii];
                let g = GRef { root: ri as u32, file: fi as u32, item: ii as u32 };
                push(out, f.scan.strings.text(it.name), CompletionKind::Item(it.kind), self.container_of(g), Some(g), 0);
            }
        }
    }

    fn go_package_names(&self, pkgs: &[(u32, u32)], exported_only: bool, out: &mut Vec<Cand>) {
        for (r, p) in pkgs {
            let root = &self.ix.roots[*r as usize];
            let Some(pk) = root.go.packages.get(*p as usize) else { continue };
            for fid in &pk.files {
                let s = self.scan(*r, *fid);
                for (ii, it) in s.items.iter().enumerate() {
                    if it.parent != NO_PARENT || it.name == 0 || matches!(it.kind, Kind::Method | Kind::Package | Kind::Field) {
                        continue;
                    }
                    if exported_only && !is_exported(s.strings.get(it.name)) {
                        continue;
                    }
                    push(out, s.strings.text(it.name), CompletionKind::Item(it.kind), String::new(), Some(GRef { root: *r, file: *fid, item: ii as u32 }), 0);
                }
            }
        }
    }
}

pub(crate) fn complete(ix: &Index, path: &Path, line: u32, col: u32, text: &str, limit: usize) -> Vec<Completion> {
    let limit = clamp_limit(limit, ix.opts.max_results);
    let v = View::new(ix, path, text);
    let off = offset_of(text, line, col);
    let cx = Cx::new(v.lang, text, off, &ix.limits);
    // inside a string, a char or a comment there is nothing to complete
    if cx.in_comment() {
        return Vec::new();
    }
    for t in &cx.toks {
        if (t.start as usize) < off && off < t.end as usize && matches!(t.kind, T::Str | T::Char | T::DocOuter | T::DocInner) {
            return Vec::new();
        }
        if t.start as usize > off {
            break;
        }
    }
    let (prefix, prev): (String, Option<usize>) = match cx.ti {
        Some(t) => {
            let a = cx.toks[t].start as usize;
            (text.get(a..off.max(a)).unwrap_or("").to_string(), t.checked_sub(1))
        }
        None => (String::new(), cx.after.checked_sub(1)),
    };
    let mut cands: Vec<Cand> = Vec::new();
    let after_dot = prev.map(|p| cx.is_punct(p, b'.') && !(p >= 1 && cx.toks[p - 1].kind == T::DotDot)).unwrap_or(false);
    let after_path = prev.map(|p| cx.toks[p].kind == T::PathSep).unwrap_or(false);
    match v.lang {
        Lang::Rust => {
            let site = v.rust_site(off);
            if after_dot {
                let p = prev.unwrap_or(0);
                let locals = v.rust_locals_at(&cx, &site);
                let ty = if p >= 1 { v.rust_expr_type(&cx, &site, &locals, p - 1, 0) } else { None };
                if let Some(t) = &ty {
                    v.member_names(t, &mut cands);
                }
                if cands.is_empty() {
                    v.member_names_anywhere(&prefix, &cx, &mut cands);
                }
            } else if after_path {
                let p = prev.unwrap_or(0);
                let mut segs: Vec<String> = Vec::new();
                let mut k = p;
                while k >= 1 && cx.toks[k].kind == T::PathSep && cx.toks[k - 1].kind == T::Ident {
                    segs.insert(0, cx.text(k - 1).to_string());
                    if k >= 3 && cx.toks[k - 2].kind == T::PathSep {
                        k -= 2;
                    } else {
                        break;
                    }
                }
                if !segs.is_empty() && site.node != NO_NODE {
                    for d in v.path_defs(site.root, site.node, &segs, &site.self_ty, 0) {
                        match d {
                            Def::Mod(r, n) => v.rust_module_names(r, n, 0, &mut cands),
                            Def::Item(g) => v.rust_assoc_names(g, &mut cands),
                        }
                    }
                }
            } else {
                for l in v.rust_locals_at(&cx, &site) {
                    local_cand(&l, &mut cands);
                }
                if site.node != NO_NODE {
                    v.rust_module_names(site.root, site.node, 0, &mut cands);
                    let m = v.rust_meta(site.root);
                    let ci = m.mods[site.node as usize].crate_idx;
                    if ci != u32::MAX {
                        let c = &m.crates[ci as usize];
                        push(&mut cands, c.ident.clone(), CompletionKind::Crate, String::new(), None, 0);
                        for d in &c.deps {
                            push(&mut cands, d.ident.clone(), CompletionKind::Crate, String::new(), None, 0);
                        }
                    }
                    for kw in ["crate", "self", "super"] {
                        push(&mut cands, kw.to_string(), CompletionKind::Module, String::new(), None, 0);
                    }
                } else {
                    let s = v.cur.get();
                    for (i, it) in s.items.iter().enumerate() {
                        if it.parent == NO_PARENT && it.name != 0 && !matches!(it.kind, Kind::Impl | Kind::Field | Kind::Variant) {
                            push(&mut cands, s.strings.text(it.name), CompletionKind::Item(it.kind), String::new(), Some(GRef { root: v.cur_root.unwrap_or(0) as u32, file: v.cur_fid, item: i as u32 }), 0);
                        }
                    }
                }
                if !site.self_ty.is_empty() {
                    push(&mut cands, "Self".to_string(), CompletionKind::Module, site.self_ty.clone(), None, 0);
                }
                // items declared in the bodies that hold the cursor
                let s = v.cur.get();
                for (i, it) in s.items.iter().enumerate() {
                    if it.has(F_IN_BODY) && it.parent != NO_PARENT && site.chain.contains(&it.parent) && it.name != 0 && !matches!(it.kind, Kind::Impl | Kind::Field | Kind::Variant) {
                        push(&mut cands, s.strings.text(it.name), CompletionKind::Item(it.kind), String::new(), Some(GRef { root: v.cur_root.unwrap_or(0) as u32, file: v.cur_fid, item: i as u32 }), 10);
                    }
                }
            }
        }
        Lang::Go => {
            let site: GoSite = v.go_site(off);
            let locals = v.go_locals_at(&cx, &site);
            if after_dot {
                let p = prev.unwrap_or(0);
                let mut done = false;
                if p >= 1 && cx.toks[p - 1].kind == T::Ident {
                    let q = cx.text(p - 1).to_string();
                    if !locals.iter().any(|l| l.name == q) {
                        if let Some((_, ipath, _)) = v.go_imports().into_iter().find(|(n, _, _)| *n == q) {
                            let pk = v.go_pkgs_of_import(&site, &ipath);
                            v.go_package_names(&pk, true, &mut cands);
                            done = true;
                        }
                    }
                }
                if !done {
                    let ty = if p >= 1 { v.go_expr_type(&cx, &site, &locals, p - 1, 0) } else { None };
                    if let Some(t) = &ty {
                        v.member_names(t, &mut cands);
                    }
                    if cands.is_empty() {
                        v.member_names_anywhere(&prefix, &cx, &mut cands);
                    }
                }
            } else if !after_path {
                for l in &locals {
                    local_cand(l, &mut cands);
                }
                let here: Vec<(u32, u32)> = site.pkgs.iter().map(|p| (site.root, *p)).collect();
                v.go_package_names(&here, false, &mut cands);
                for (name, ipath, flags) in v.go_imports() {
                    if flags & U_BLANK != 0 {
                        continue;
                    }
                    if flags & U_DOT != 0 {
                        let pk = v.go_pkgs_of_import(&site, &ipath);
                        v.go_package_names(&pk, true, &mut cands);
                    } else {
                        push(&mut cands, name, CompletionKind::Module, ipath, None, 0);
                    }
                }
            }
        }
    }
    // rank
    let q = prefix.as_bytes();
    let mut best: HashMap<(String, u8), (u32, usize)> = HashMap::new();
    let mut scored: Vec<(u32, usize)> = Vec::new();
    for (i, c) in cands.iter().enumerate() {
        let base = if q.is_empty() { 100 } else { fuzzy_score(c.label.as_bytes(), q) };
        if base == 0 {
            continue;
        }
        let case = if !q.is_empty() && c.label.as_bytes().starts_with(q) { 5 } else { 0 };
        let same_file = match c.item {
            Some(g) if v.is_cur(g.root, g.file) => 20,
            _ => 0,
        };
        let sc = base + c.boost + case + same_file;
        let kind_key = match c.kind {
            CompletionKind::Local => 0u8,
            CompletionKind::Item(k) => k as u8,
            CompletionKind::Module => 100,
            CompletionKind::Crate => 101,
        };
        let key = (c.label.clone(), kind_key);
        match best.get(&key) {
            Some((s0, _)) if *s0 >= sc => {}
            _ => {
                best.insert(key, (sc, i));
            }
        }
    }
    for (_, (sc, i)) in best {
        scored.push((sc, i));
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(cands[a.1].label.len().cmp(&cands[b.1].label.len())).then(cands[a.1].label.cmp(&cands[b.1].label)));
    scored.truncate(limit);
    // the detail of the first few: the signature
    let mut out: Vec<Completion> = Vec::with_capacity(scored.len());
    for (rank, (sc, i)) in scored.into_iter().enumerate() {
        let c = &cands[i];
        let mut detail = String::new();
        match (&c.item, c.kind) {
            (Some(g), _) if rank < 24 => {
                let it = *v.item(*g);
                // only the bytes of the signature are read, never the whole file
                let a = it.start as usize;
                let len = (it.sig_end.saturating_sub(it.start) as usize).min(SIG_READ_BYTES);
                let sig: Option<Vec<u8>> = if v.is_cur(g.root, g.file) {
                    Some(clip(text.as_bytes(), a, a + len))
                } else if let Some(t) = ix.kept_text(g.root, g.file) {
                    Some(clip(t, a, a + len))
                } else {
                    read_range(&v.file_path(g.root, g.file), a as u64, len as u64)
                };
                if let Some(bytes) = sig {
                    let t = String::from_utf8_lossy(&bytes).split_whitespace().collect::<Vec<_>>().join(" ");
                    detail = t.chars().take(160).collect();
                }
            }
            (None, CompletionKind::Local) => detail = c.container.clone(),
            _ => {}
        }
        out.push(Completion { label: c.label.clone(), kind: c.kind, detail, container: if matches!(c.kind, CompletionKind::Local) { String::new() } else { c.container.clone() }, score: sc });
    }
    out
}
