//! Go name resolution without types: package scope by folder and package clause, imports to
//! packages through the import paths of the roots, selectors on locals with a cheap type, methods
//! by receiver name.

use crate::cargo::NO_NODE;
use crate::locals::Local;
use crate::model::*;
use crate::qrust::Hit;
use crate::qrust::Def;
use crate::query::*;
use crate::scan_go::is_exported;
use crate::tok::T;

static GO_KEYWORDS: [&str; 25] = [
    "break", "case", "chan", "const", "continue", "default", "defer", "else", "fallthrough", "for", "func", "go", "goto", "if", "import", "interface", "map", "package", "range", "return", "select", "struct", "switch", "type", "var",
];

pub(crate) struct GoSite {
    pub root: u32,
    /// The packages of the file's folder with its package name (usually one).
    pub pkgs: Vec<u32>,
    pub dir: String,
    pub fn_item: Option<u32>,
}

fn dir_of(rel: &str) -> &str {
    crate::cargo::parent_dir_of(rel)
}

impl<'a> View<'a> {
    pub fn go_site(&self, off: usize) -> GoSite {
        let s = self.cur.get();
        let o = off as u32;
        let mut fn_item = None;
        for (i, it) in s.items.iter().enumerate() {
            if it.start <= o && o <= it.end {
                if matches!(it.kind, Kind::Fn | Kind::Method) {
                    fn_item = Some(i as u32);
                }
            }
        }
        let root = self.cur_root.unwrap_or(0) as u32;
        let dir = dir_of(&self.rel).to_string();
        let mut pkgs = Vec::new();
        if self.cur_root.is_some() {
            let pname = if s.package != 0 { s.strings.text(s.package) } else { String::new() };
            if let Some(v) = self.ix.roots[root as usize].go.by_dir.get(&dir) {
                for p in v {
                    if self.ix.roots[root as usize].go.packages[*p as usize].name == pname {
                        pkgs.push(*p);
                    }
                }
            }
        }
        GoSite { root, pkgs, dir, fn_item }
    }

    pub fn go_locals_at(&self, cx: &Cx, site: &GoSite) -> Vec<Local> {
        let Some(f) = site.fn_item else { return Vec::new() };
        let it = self.cur.get().items[f as usize];
        let mut l = fn_locals(self, cx, &it, "");
        l.retain(|x| (x.start as usize) <= cx.off || x.param);
        l
    }

    /// The packages an import path names, in every root.
    pub fn go_pkgs_of_import(&self, site: &GoSite, path: &str) -> Vec<(u32, u32)> {
        let mut out = Vec::new();
        for (ri, r) in self.ix.roots.iter().enumerate() {
            if let Some(v) = r.go.by_import.get(path) {
                for p in v {
                    out.push((ri as u32, *p));
                }
            }
        }
        if out.is_empty() && (site.root as usize) < self.ix.roots.len() {
            // a local `replace`: the folder of the replaced module
            let r = &self.ix.roots[site.root as usize];
            for m in &r.go.modules {
                for (old, new, local) in &m.replaces {
                    if *local && (path == old || path.starts_with(&format!("{}/", old))) {
                        let rest = path[old.len()..].trim_start_matches('/');
                        let dir = crate::cargo::join_rel(new, rest);
                        if let Some(v) = r.go.by_dir.get(&dir) {
                            for p in v {
                                out.push((site.root, *p));
                            }
                        }
                    }
                }
            }
        }
        out
    }

    /// The imports of the buffer: (binding name, import path, flags).
    pub fn go_imports(&self) -> Vec<(String, String, u16)> {
        let s = self.cur.get();
        s.uses
            .iter()
            .map(|u| {
                let path = s.strings.text(u.path);
                let name = if u.alias != 0 { s.strings.text(u.alias) } else { crate::gomod::default_import_name(&path) };
                (name, path, u.flags)
            })
            .collect()
    }

    /// Top-level items of the given packages with this name.
    pub fn go_pkg_items(&self, pkgs: &[(u32, u32)], name: &str, exported_only: bool) -> Vec<GRef> {
        let mut out = Vec::new();
        for (r, p) in pkgs {
            let mut cands = Vec::new();
            self.by_name_in(*r, name, &mut cands);
            let go = &self.ix.roots[*r as usize].go;
            for g in cands {
                let fp = if self.is_cur(g.root, g.file) {
                    // the buffer: its package is the one of the folder and clause
                    None
                } else {
                    go.file_pkg.get(g.file as usize).copied()
                };
                let in_pkg = match fp {
                    Some(x) => x == *p,
                    None => {
                        let dir = &go.packages[*p as usize].dir;
                        dir_of(&self.rel) == dir.as_str() && self.cur.get().package != 0 && self.cur.get().strings.text(self.cur.get().package) == go.packages[*p as usize].name
                    }
                };
                if !in_pkg {
                    continue;
                }
                let it = self.item(g);
                if it.parent != NO_PARENT || matches!(it.kind, Kind::Method | Kind::Field | Kind::IfaceMethod | Kind::Package) {
                    continue;
                }
                if exported_only && !is_exported(name.as_bytes()) {
                    continue;
                }
                out.push(g);
            }
        }
        out
    }

    /// Members of the named type: fields, interface methods, methods by receiver, and what embedded types give.
    pub fn go_members(&self, site: &GoSite, ty: &str, name: &str, depth: u8, out: &mut Vec<GRef>) {
        if depth > 3 {
            return;
        }
        let types: Vec<GRef> = self.by_name_all(ty).into_iter().filter(|g| self.item(*g).kind.is_type() && self.item(*g).parent == NO_PARENT).collect();
        let types = self.rank_go(site, types);
        for t in &types {
            let s = self.scan(t.root, t.file);
            for c in self.children(*t) {
                let ci = &s.items[c as usize];
                if s.strings.get(ci.name) == name.as_bytes() {
                    out.push(GRef { root: t.root, file: t.file, item: c });
                }
            }
            // methods with this receiver in the folder of the type
            let tdir = dir_of(&self.rel_of(t.root, t.file)).to_string();
            let mut cands = Vec::new();
            self.by_name_in(t.root, name, &mut cands);
            for g in cands {
                let it = self.item(g);
                if it.kind == Kind::Method && self.scan(g.root, g.file).strings.get(it.extra) == ty.as_bytes() && dir_of(&self.rel_of(g.root, g.file)) == tdir {
                    out.push(g);
                }
            }
            // embedded types
            if out.is_empty() {
                for c in self.children(*t) {
                    let ci = &s.items[c as usize];
                    if ci.has(F_EMBEDDED) {
                        let emb = s.strings.text(ci.name);
                        self.go_members(site, &emb, name, depth + 1, out);
                    }
                }
            }
        }
    }

    pub fn rel_of(&self, root: u32, file: u32) -> String {
        if self.is_cur(root, file) {
            return self.rel.clone();
        }
        self.ix.roots[root as usize].files[file as usize].rel.clone()
    }

    /// Nearest first: same folder, same root, elsewhere; test files last.
    pub fn rank_go(&self, site: &GoSite, mut v: Vec<GRef>) -> Vec<GRef> {
        let key = |g: &GRef| {
            let rel = self.rel_of(g.root, g.file);
            let mut p = if g.root == site.root && dir_of(&rel) == site.dir.as_str() {
                0
            } else if g.root == site.root {
                1
            } else {
                2
            };
            if rel.ends_with("_test.go") {
                p += 10;
            }
            (p, g.root, g.file, g.item)
        };
        v.sort_by_key(|g| key(g));
        v.dedup();
        v
    }

    /// The base name of the type of the Go expression that ends at token `end`.
    pub fn go_expr_type(&self, cx: &Cx, site: &GoSite, locals: &[Local], end: usize, depth: u8) -> Option<String> {
        if depth > 6 || end >= cx.toks.len() {
            return None;
        }
        let t = &cx.toks[end];
        match t.kind {
            T::Ident => {
                let name = cx.text(end);
                if end >= 2 && cx.is_punct(end - 1, b'.') {
                    // pkg.Var is a variable of a package; x.f a field
                    if cx.toks[end - 2].kind == T::Ident && !locals.iter().any(|l| l.name == cx.text(end - 2)) && self.go_imports().iter().any(|(n, _, _)| n == cx.text(end - 2)) {
                        return None;
                    }
                    let owner = self.go_expr_type(cx, site, locals, end - 2, depth + 1)?;
                    return self.go_member_type(site, &owner, name, false);
                }
                if let Some(l) = locals.iter().rev().find(|l| l.name == name) {
                    if !l.ty.is_empty() {
                        return Some(l.ty.clone());
                    }
                    let (q, f) = l.init.as_ref()?;
                    return self.go_call_result(site, q, f);
                }
                None
            }
            T::Punct if t.ch == b')' => {
                let mut dp = 0i32;
                let mut k = end as isize;
                while k >= 0 {
                    let tk = &cx.toks[k as usize];
                    if tk.kind == T::Punct {
                        if matches!(tk.ch, b')' | b']' | b'}') {
                            dp += 1;
                        } else if matches!(tk.ch, b'(' | b'[' | b'{') {
                            dp -= 1;
                            if dp == 0 {
                                break;
                            }
                        }
                    }
                    k -= 1;
                }
                if k < 1 {
                    return None;
                }
                let callee = k as usize - 1;
                if cx.toks[callee].kind != T::Ident {
                    return None;
                }
                let f = cx.text(callee).to_string();
                if callee >= 2 && cx.is_punct(callee - 1, b'.') {
                    if cx.toks[callee - 2].kind == T::Ident && !locals.iter().any(|l| l.name == cx.text(callee - 2)) {
                        // pkg.Func(...)
                        let alias = cx.text(callee - 2).to_string();
                        if let Some((_, path, _)) = self.go_imports().into_iter().find(|(n, _, _)| *n == alias) {
                            let pk = self.go_pkgs_of_import(site, &path);
                            for g in self.go_pkg_items(&pk, &f, true) {
                                if self.item(g).kind == Kind::Fn && self.item(g).extra != 0 {
                                    return Some(self.extra(g).to_string());
                                }
                            }
                            return None;
                        }
                    }
                    let owner = self.go_expr_type(cx, site, locals, callee - 2, depth + 1)?;
                    return self.go_member_type(site, &owner, &f, true);
                }
                let here: Vec<(u32, u32)> = site.pkgs.iter().map(|p| (site.root, *p)).collect();
                for g in self.go_pkg_items(&here, &f, false) {
                    if self.item(g).kind == Kind::Fn && self.item(g).extra != 0 {
                        return Some(self.extra(g).to_string());
                    }
                }
                None
            }
            _ => None,
        }
    }

    /// The result type of the call `q.f(..)` (`q` an import name) or `f(..)` in the package.
    pub fn go_call_result(&self, site: &GoSite, q: &str, f: &str) -> Option<String> {
        let pk: Vec<(u32, u32)> = if q.is_empty() {
            site.pkgs.iter().map(|p| (site.root, *p)).collect()
        } else {
            let (_, path, _) = self.go_imports().into_iter().find(|(n, _, _)| n == q)?;
            self.go_pkgs_of_import(site, &path)
        };
        for g in self.go_pkg_items(&pk, f, !q.is_empty()) {
            if self.item(g).kind == Kind::Fn && self.item(g).extra != 0 {
                return Some(self.extra(g).to_string());
            }
        }
        None
    }

    pub fn go_member_type(&self, site: &GoSite, owner: &str, name: &str, call: bool) -> Option<String> {
        let mut found = Vec::new();
        self.go_members(site, owner, name, 0, &mut found);
        for g in found {
            let it = self.item(g);
            let s = self.scan(g.root, g.file);
            if call {
                match it.kind {
                    Kind::Method if it.extra2 != 0 => return Some(s.strings.text(it.extra2)),
                    Kind::IfaceMethod if it.extra2 != 0 => return Some(s.strings.text(it.extra2)),
                    Kind::Fn if it.extra != 0 => return Some(s.strings.text(it.extra)),
                    _ => {}
                }
            } else if it.kind == Kind::Field && it.extra != 0 {
                return Some(s.strings.text(it.extra));
            }
        }
        None
    }

    pub fn go_lookup(&self, cx: &Cx, site: &GoSite, ti: usize) -> (Vec<Hit>, bool) {
        let name = cx.text(ti).to_string();
        if self.cur_root.is_some() {
            if let Some(g) = self.declared_at(cx.toks[ti].start) {
                return (vec![Hit::Def(Def::Item(g))], true);
            }
        }
        if GO_KEYWORDS.contains(&name.as_str()) {
            return (Vec::new(), true);
        }
        let imports = self.go_imports();
        let here: Vec<(u32, u32)> = site.pkgs.iter().map(|p| (site.root, *p)).collect();
        let locals = self.go_locals_at(cx, site);
        if ti >= 2 && cx.is_punct(ti - 1, b'.') {
            if cx.toks[ti - 2].kind == T::Ident {
                let q = cx.text(ti - 2).to_string();
                let shadowed = locals.iter().any(|l| l.name == q);
                if !shadowed {
                    if let Some((_, path, _)) = imports.iter().find(|(n, _, _)| *n == q) {
                        let pk = self.go_pkgs_of_import(site, path);
                        let items = self.go_pkg_items(&pk, &name, true);
                        if !items.is_empty() {
                            let items = self.rank_go(site, items);
                            return (items.into_iter().map(|g| Hit::Def(Def::Item(g))).collect(), true);
                        }
                        // the package is not indexed: items of that name in a package with that name
                        let want = crate::gomod::default_import_name(path);
                        let mut v = self.by_name_all(&name);
                        v.retain(|g| {
                            let it = self.item(*g);
                            it.parent == NO_PARENT && !matches!(it.kind, Kind::Method | Kind::Field) && self.go_pkg_name_of(*g) == want && is_exported(name.as_bytes())
                        });
                        return (self.rank_go(site, v).into_iter().map(|g| Hit::Def(Def::Item(g))).collect(), false);
                    }
                }
            }
            if let Some(ty) = self.go_expr_type(cx, site, &locals, ti - 2, 0) {
                let mut found = Vec::new();
                self.go_members(site, &ty, &name, 0, &mut found);
                if !found.is_empty() {
                    let found = self.rank_go(site, found);
                    return (found.into_iter().map(|g| Hit::Def(Def::Item(g))).collect(), true);
                }
            }
            let mut v = self.by_name_all(&name);
            v.retain(|g| matches!(self.item(*g).kind, Kind::Method | Kind::Field | Kind::IfaceMethod));
            return (self.rank_go(site, v).into_iter().map(|g| Hit::Def(Def::Item(g))).collect(), false);
        }
        // a bare name
        if let Some(l) = locals.iter().rev().find(|l| l.name == name) {
            return (vec![Hit::Local(l.clone())], true);
        }
        let items = self.go_pkg_items(&here, &name, false);
        if !items.is_empty() {
            let items = self.rank_go(site, items);
            return (items.into_iter().map(|g| Hit::Def(Def::Item(g))).collect(), true);
        }
        if let Some((_, path, _)) = imports.iter().find(|(n, _, f)| *n == name && f & (U_DOT | U_BLANK) == 0) {
            let pk = self.go_pkgs_of_import(site, path);
            if !pk.is_empty() {
                return (pk.into_iter().map(|(r, p)| Hit::Pkg(r, p)).collect(), true);
            }
        }
        for (_, path, f) in imports.iter().filter(|(_, _, f)| f & U_DOT != 0) {
            let _ = f;
            let pk = self.go_pkgs_of_import(site, path);
            let items = self.go_pkg_items(&pk, &name, true);
            if !items.is_empty() {
                return (items.into_iter().map(|g| Hit::Def(Def::Item(g))).collect(), true);
            }
        }
        let mut v = self.by_name_all(&name);
        v.retain(|g| {
            let it = self.item(*g);
            it.parent == NO_PARENT && !matches!(it.kind, Kind::Method | Kind::Package)
        });
        if v.is_empty() {
            v = self.by_name_all(&name);
        }
        (self.rank_go(site, v).into_iter().map(|g| Hit::Def(Def::Item(g))).collect(), false)
    }

    pub fn go_pkg_name_of(&self, g: GRef) -> String {
        if self.is_cur(g.root, g.file) {
            let s = self.cur.get();
            return s.strings.text(s.package);
        }
        let go = &self.ix.roots[g.root as usize].go;
        match go.file_pkg.get(g.file as usize) {
            Some(p) if *p != NO_NODE => go.packages[*p as usize].name.clone(),
            _ => String::new(),
        }
    }

    pub fn pkg_location(&self, root: u32, pkg: u32, exact: bool) -> Option<Location> {
        let p = self.ix.roots[root as usize].go.packages.get(pkg as usize)?;
        let fid = *p.files.iter().find(|f| !self.ix.roots[root as usize].files[**f as usize].rel.ends_with("_test.go")).or(p.files.first())?;
        let s = self.scan(root, fid);
        let (line, col) = s.items.iter().find(|i| i.kind == Kind::Package).map(|i| (i.line, i.name_col as u32)).unwrap_or((0, 0));
        Some(Location { path: self.file_path(root, fid), line, column: col, end_line: line, kind: LocKind::Module, name: p.name.clone(), container: p.import_path.clone(), exact })
    }
}
