//! Rust name resolution without types: modules, `use`, globs, `crate`/`self`/`super`/`Self`,
//! associated items through the impl blocks of a type name, locals and the few receiver types the
//! code says outright.

use crate::cargo::NO_NODE;
use crate::locals::Local;
use crate::model::*;
use crate::query::*;
use crate::tok::T;

const MAX_DEPTH: u8 = 12;
/// The most module lookups one query makes.
const MAX_STEPS: u32 = 4000;

/// Words that never name an item (`self`, `Self`, `crate` and `super` do and are not in the list).
static RUST_KEYWORDS: [&str; 41] = [
    "as", "async", "await", "break", "const", "continue", "dyn", "else", "enum", "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "static", "struct", "trait", "true", "type", "unsafe", "use", "where", "while", "union", "box", "do", "final", "try", "yield", "macro",
];

/// What a path can name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Def {
    Mod(u32, u32),
    Item(GRef),
}

/// Where the cursor is.
pub(crate) struct Site {
    pub root: u32,
    pub node: u32,
    /// The items that hold the cursor, outermost first.
    pub chain: Vec<u32>,
    pub self_ty: String,
    pub fn_item: Option<u32>,
}

impl<'a> View<'a> {
    pub fn rust_meta(&self, root: u32) -> &crate::cargo::RustMeta {
        &self.ix.roots[root as usize].rust
    }

    pub fn rust_site(&self, off: usize) -> Site {
        let s = self.cur.get();
        let o = off as u32;
        let mut chain: Vec<u32> = Vec::new();
        for (i, it) in s.items.iter().enumerate() {
            if it.start <= o && o <= it.end && it.kind != Kind::Field && it.kind != Kind::Variant {
                chain.push(i as u32);
            }
        }
        // keep only a real nesting chain
        let mut clean: Vec<u32> = Vec::new();
        for c in chain {
            let p = s.items[c as usize].parent;
            if p == NO_PARENT || clean.contains(&p) {
                clean.push(c);
            }
        }
        let mut self_ty = String::new();
        let mut fn_item = None;
        for c in &clean {
            let it = &s.items[*c as usize];
            match it.kind {
                Kind::Impl => self_ty = s.strings.text(it.extra),
                Kind::Trait => self_ty = s.strings.text(it.name),
                Kind::Fn => fn_item = Some(*c),
                _ => {}
            }
        }
        let root = self.cur_root.unwrap_or(0) as u32;
        let mut node = NO_NODE;
        if self.cur_root.is_some() && self.cur_fid != u32::MAX {
            let m = self.rust_meta(root);
            if let Some(n) = m.file_node.get(self.cur_fid as usize).copied() {
                node = n;
                for c in &clean {
                    let it = &s.items[*c as usize];
                    if it.kind == Kind::Mod && it.has(F_HAS_BODY) && node != NO_NODE {
                        let name = s.strings.text(it.name);
                        let next = m.mods[node as usize].children.iter().find(|(n, _)| *n == name).map(|(_, c)| *c);
                        match next {
                            Some(c) => node = c,
                            None => break,
                        }
                    }
                }
            }
        }
        Site { root, node, chain: clean, self_ty, fn_item }
    }

    fn top_of(&self, root: u32, mut node: u32) -> u32 {
        let m = self.rust_meta(root);
        let mut guard = 0;
        while node != NO_NODE && m.mods[node as usize].parent != NO_NODE && guard < 256 {
            node = m.mods[node as usize].parent;
            guard += 1;
        }
        node
    }

    /// The root module of the library target of a crate (or its first target).
    fn crate_root_node(&self, root: u32, crate_idx: u32) -> Option<u32> {
        let c = self.rust_meta(root).crates.get(crate_idx as usize)?;
        let t = c.targets.iter().find(|t| t.kind == crate::cargo::TargetKind::Lib).or_else(|| c.targets.first())?;
        if t.node == NO_NODE {
            None
        } else {
            Some(t.node)
        }
    }

    /// The crate a name refers to from module `node`: a dependency, or the crate itself.
    fn crate_named(&self, root: u32, node: u32, name: &str) -> Vec<Def> {
        let m = self.rust_meta(root);
        let mut out = Vec::new();
        let ci = if node == NO_NODE { u32::MAX } else { m.mods[node as usize].crate_idx };
        if ci == u32::MAX {
            return out;
        }
        let c = &m.crates[ci as usize];
        if c.ident == name {
            if let Some(n) = self.crate_root_node(root, ci) {
                out.push(Def::Mod(root, n));
            }
        }
        for d in &c.deps {
            if d.ident == name {
                if let Some((r, k)) = d.target {
                    if let Some(n) = self.crate_root_node(r, k) {
                        out.push(Def::Mod(r, n));
                    }
                }
            }
        }
        out
    }

    /// The items declared directly in a module, with this name.
    fn declared_in(&self, root: u32, node: u32, name: &str, out: &mut Vec<Def>) {
        let m = self.rust_meta(root);
        let n = &m.mods[node as usize];
        if let Some((_, c)) = n.children.iter().find(|(cn, _)| cn == name) {
            out.push(Def::Mod(root, *c));
        }
        let mut cands = Vec::new();
        self.by_name_in(root, name, &mut cands);
        for g in cands {
            if g.file != n.file {
                continue;
            }
            let it = self.item(g);
            if it.parent != n.scope_item || matches!(it.kind, Kind::Field | Kind::Variant | Kind::Impl) {
                continue;
            }
            if it.kind == Kind::Mod && n.children.iter().any(|(cn, _)| cn == name) {
                continue;
            }
            out.push(Def::Item(g));
        }
    }

    /// Resolves `name` as seen from module `node`: declared items, `use` bindings, glob imports.
    /// Each (module, name) is worked out once per query; a cycle of imports gives nothing.
    pub fn name_in_module(&self, root: u32, node: u32, name: &str, depth: u8, out: &mut Vec<Def>) {
        if depth > MAX_DEPTH || node == NO_NODE {
            return;
        }
        let key = (root, node, crate::index::name_key(name.as_bytes()));
        let cached = self.memo.borrow().get(&key).cloned();
        match cached {
            Some(Some(v)) => {
                for d in v {
                    if !out.contains(&d) {
                        out.push(d);
                    }
                }
                return;
            }
            Some(None) => return,
            None => {}
        }
        if self.steps.get() >= MAX_STEPS {
            self.over_budget.set(true);
            return;
        }
        self.steps.set(self.steps.get() + 1);
        self.memo.borrow_mut().insert(key, None);
        let mut local: Vec<Def> = Vec::new();
        self.name_in_module_uncached(root, node, name, depth, &mut local);
        self.memo.borrow_mut().insert(key, Some(local.clone()));
        for d in local {
            if !out.contains(&d) {
                out.push(d);
            }
        }
    }

    fn name_in_module_uncached(&self, root: u32, node: u32, name: &str, depth: u8, out: &mut Vec<Def>) {
        let before = out.len();
        self.declared_in(root, node, name, out);
        let m = self.rust_meta(root);
        let n = &m.mods[node as usize];
        let scan = self.scan(root, n.file);
        let mut globs: Vec<usize> = Vec::new();
        for (ui, u) in scan.uses.iter().enumerate() {
            if u.parent != n.scope_item {
                continue;
            }
            if u.flags & U_GLOB != 0 {
                globs.push(ui);
            } else if u.alias != 0 && scan.strings.get(u.alias) == name.as_bytes() {
                let path = scan.strings.text(u.path);
                let mut defs = Vec::new();
                self.resolve_use_path(root, node, &path, depth + 1, &mut defs);
                for d in defs {
                    if !out.contains(&d) {
                        out.push(d);
                    }
                }
            }
        }
        if out.len() > before {
            return;
        }
        for ui in globs {
            let u = &scan.uses[ui];
            let path = scan.strings.text(u.path);
            let mut defs = Vec::new();
            self.resolve_use_path(root, node, &path, depth + 1, &mut defs);
            for d in defs {
                match d {
                    Def::Mod(r, nn) => {
                        if (r, nn) != (root, node) {
                            self.name_in_module(r, nn, name, depth + 1, out);
                        }
                    }
                    Def::Item(g) => self.members_of(Def::Item(g), name, out),
                }
            }
            if out.len() > before {
                return;
            }
        }
    }

    /// Resolves the path of a `use` seen from module `node`.
    pub fn resolve_use_path(&self, root: u32, node: u32, path: &str, depth: u8, out: &mut Vec<Def>) {
        let segs: Vec<&str> = path.split("::").filter(|s| !s.is_empty()).collect();
        if segs.is_empty() || depth > MAX_DEPTH {
            return;
        }
        let segs: Vec<String> = segs.iter().map(|s| s.to_string()).collect();
        let mut defs = self.path_defs(root, node, &segs, "", depth);
        if defs.is_empty() {
            // edition 2015: a path in a `use` starts at the crate root
            let top = self.top_of(root, node);
            if top != NO_NODE && top != node {
                defs = self.path_defs(root, top, &segs, "", depth);
            }
        }
        for d in defs {
            if !out.contains(&d) {
                out.push(d);
            }
        }
    }

    /// Resolves a path from module `node`. `self_ty` serves `Self`.
    pub fn path_defs(&self, root: u32, node: u32, segs: &[String], self_ty: &str, depth: u8) -> Vec<Def> {
        let mut cur: Vec<Def> = Vec::new();
        if segs.is_empty() || node == NO_NODE {
            return cur;
        }
        let m = self.rust_meta(root);
        let mut start = 1;
        match segs[0].as_str() {
            "crate" => cur.push(Def::Mod(root, self.top_of(root, node))),
            "self" => cur.push(Def::Mod(root, node)),
            "super" => {
                let mut n = node;
                let mut k = 0;
                while k < segs.len() && segs[k] == "super" {
                    let p = m.mods[n as usize].parent;
                    if p == NO_NODE {
                        return Vec::new();
                    }
                    n = p;
                    k += 1;
                }
                start = k;
                cur.push(Def::Mod(root, n));
            }
            "Self" => {
                if self_ty.is_empty() {
                    return cur;
                }
                for g in self.type_items_named(self_ty) {
                    cur.push(Def::Item(g));
                }
            }
            first => {
                self.name_in_module(root, node, first, depth, &mut cur);
                if cur.is_empty() {
                    cur = self.crate_named(root, node, first);
                }
            }
        }
        for seg in &segs[start..] {
            let mut next: Vec<Def> = Vec::new();
            for d in &cur {
                match d {
                    Def::Mod(r, n) => self.name_in_module(*r, *n, seg, depth + 1, &mut next),
                    Def::Item(_) => self.members_of(*d, seg, &mut next),
                }
            }
            cur = next;
            if cur.is_empty() {
                break;
            }
        }
        cur
    }

    /// The items that define a type named `name` (struct, enum, union, trait, alias) in all roots.
    pub fn type_items_named(&self, name: &str) -> Vec<GRef> {
        self.by_name_all(name).into_iter().filter(|g| self.item(*g).kind.is_type()).collect()
    }

    /// What `def` has under the name `name`: variants, fields, associated items of its impls.
    pub fn members_of(&self, def: Def, name: &str, out: &mut Vec<Def>) {
        let Def::Item(g) = def else { return };
        let it = *self.item(g);
        let s = self.scan(g.root, g.file);
        for c in self.children(g) {
            let ci = &s.items[c as usize];
            if s.strings.get(ci.name) == name.as_bytes() {
                out.push(Def::Item(GRef { root: g.root, file: g.file, item: c }));
            }
        }
        if it.kind == Kind::Trait {
            return;
        }
        let tname = s.strings.text(it.name);
        for imp in self.impls_of(&tname) {
            let isc = self.scan(imp.root, imp.file);
            for c in self.children(imp) {
                let ci = &isc.items[c as usize];
                if isc.strings.get(ci.name) == name.as_bytes() {
                    let d = Def::Item(GRef { root: imp.root, file: imp.file, item: c });
                    if !out.contains(&d) {
                        out.push(d);
                    }
                }
            }
            // a trait implemented here gives its default items
            let imp_it = self.item(imp);
            if imp_it.has(F_TRAIT_IMPL) {
                let tr = isc.strings.text(imp_it.extra2);
                for tg in self.by_name_all(&tr).into_iter().filter(|x| self.item(*x).kind == Kind::Trait) {
                    let ts = self.scan(tg.root, tg.file);
                    for c in self.children(tg) {
                        if ts.strings.get(ts.items[c as usize].name) == name.as_bytes() {
                            let d = Def::Item(GRef { root: tg.root, file: tg.file, item: c });
                            if !out.contains(&d) {
                                out.push(d);
                            }
                        }
                    }
                }
            }
        }
    }

    /// Every named member of a type: fields, variants, and the items of its impls.
    pub fn all_members_of(&self, ty: &str, out: &mut Vec<GRef>) {
        for g in self.type_items_named(ty) {
            let s = self.scan(g.root, g.file);
            let it = &s.items[g.item as usize];
            if it.kind == Kind::Trait || matches!(it.kind, Kind::Struct | Kind::Enum | Kind::Union) {
                for c in self.children(g) {
                    out.push(GRef { root: g.root, file: g.file, item: c });
                }
            }
        }
        for imp in self.impls_of(ty) {
            let isc = self.scan(imp.root, imp.file);
            for c in self.children(imp) {
                out.push(GRef { root: imp.root, file: imp.file, item: c });
            }
            let imp_it = self.item(imp);
            if imp_it.has(F_TRAIT_IMPL) {
                let tr = isc.strings.text(imp_it.extra2);
                for tg in self.by_name_all(&tr).into_iter().filter(|x| self.item(*x).kind == Kind::Trait) {
                    for c in self.children(tg) {
                        let g = GRef { root: tg.root, file: tg.file, item: c };
                        if !out.contains(&g) {
                            out.push(g);
                        }
                    }
                }
            }
        }
    }

    /// The locals of the function that holds the cursor, up to the cursor.
    pub fn rust_locals_at(&self, cx: &Cx, site: &Site) -> Vec<Local> {
        let Some(f) = site.fn_item else { return Vec::new() };
        let it = self.cur.get().items[f as usize];
        let mut l = fn_locals(self, cx, &it, &site.self_ty);
        l.retain(|x| (x.start as usize) <= cx.off || x.param);
        l
    }

    /// The base name of the type of the expression that ends at token `end` (inclusive), when the
    /// code makes it cheap to know.
    pub fn rust_expr_type(&self, cx: &Cx, site: &Site, locals: &[Local], end: usize, depth: u8) -> Option<String> {
        if depth > 6 || end >= cx.toks.len() {
            return None;
        }
        let t = &cx.toks[end];
        match t.kind {
            T::Ident => {
                let name = cx.text(end);
                // `a.b`: the field `b` of the type of `a`
                if end >= 2 && cx.is_punct(end - 1, b'.') {
                    let owner = self.rust_expr_type(cx, site, locals, end - 2, depth + 1)?;
                    return self.field_or_method_type(&owner, name, false);
                }
                if name == "self" {
                    return if site.self_ty.is_empty() { None } else { Some(site.self_ty.clone()) };
                }
                if name == "Self" {
                    return if site.self_ty.is_empty() { None } else { Some(site.self_ty.clone()) };
                }
                if let Some(l) = locals.iter().rev().find(|l| l.name == name) {
                    if !l.ty.is_empty() {
                        return Some(l.ty.clone());
                    }
                    if let Some((ty, f)) = &l.init {
                        if f.is_empty() {
                            return Some(ty.clone());
                        }
                        return self.field_or_method_type(ty, f, true).or_else(|| if matches!(f.as_str(), "new" | "default" | "from" | "with" | "build") { Some(ty.clone()) } else { None });
                    }
                    return None;
                }
                // a type name used as a value (`Foo::`) is not an expression; a const or static has a type
                let mut defs = Vec::new();
                if site.node != NO_NODE {
                    self.name_in_module(site.root, site.node, name, 0, &mut defs);
                }
                for d in defs {
                    if let Def::Item(g) = d {
                        let it = self.item(g);
                        if matches!(it.kind, Kind::Const | Kind::Static) && it.extra != 0 {
                            return Some(self.extra(g).to_string());
                        }
                    }
                }
                None
            }
            T::Punct if t.ch == b')' => {
                // a call: find the matching '(' and read what is called
                let mut depth_p = 0i32;
                let mut k = end as isize;
                while k >= 0 {
                    let tk = &cx.toks[k as usize];
                    if tk.kind == T::Punct {
                        if tk.ch == b')' || tk.ch == b']' || tk.ch == b'}' {
                            depth_p += 1;
                        } else if tk.ch == b'(' || tk.ch == b'[' || tk.ch == b'{' {
                            depth_p -= 1;
                            if depth_p == 0 {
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
                let fname = cx.text(callee).to_string();
                if callee >= 2 && cx.is_punct(callee - 1, b'.') {
                    let owner = self.rust_expr_type(cx, site, locals, callee - 2, depth + 1)?;
                    return self.field_or_method_type(&owner, &fname, true);
                }
                if callee >= 2 && cx.toks[callee - 1].kind == T::PathSep && cx.toks[callee - 2].kind == T::Ident {
                    let owner = cx.text(callee - 2).to_string();
                    let owner = if owner == "Self" { site.self_ty.clone() } else { owner };
                    return self.field_or_method_type(&owner, &fname, true);
                }
                // a free function
                let mut defs = Vec::new();
                if site.node != NO_NODE {
                    self.name_in_module(site.root, site.node, &fname, 0, &mut defs);
                }
                for d in defs {
                    if let Def::Item(g) = d {
                        if self.item(g).kind == Kind::Fn && self.item(g).extra != 0 {
                            let r = self.extra(g).to_string();
                            return Some(r);
                        }
                    }
                }
                None
            }
            T::Punct if t.ch == b'?' && end >= 1 => None,
            _ => None,
        }
    }

    /// The type of the field `name` of `owner` (or, with `call`, the result of the method `name`).
    pub fn field_or_method_type(&self, owner: &str, name: &str, call: bool) -> Option<String> {
        let mut found: Vec<Def> = Vec::new();
        for g in self.type_items_named(owner) {
            self.members_of(Def::Item(g), name, &mut found);
        }
        for d in found {
            if let Def::Item(g) = d {
                let it = self.item(g);
                let ok = if call { it.kind == Kind::Fn } else { it.kind == Kind::Field };
                if ok && it.extra != 0 {
                    let t = self.extra(g);
                    return Some(if t == "Self" { owner.to_string() } else { t.to_string() });
                }
            }
        }
        None
    }
}


/// What a lookup found.
#[derive(Clone, Debug)]
pub(crate) enum Hit {
    Def(Def),
    Local(Local),
    /// A Go package: (root, package).
    Pkg(u32, u32),
}

impl<'a> View<'a> {
    /// How near an item is to the cursor: same file, same crate, same root, elsewhere. Lower is nearer.
    pub fn proximity(&self, site_root: u32, site_crate: Option<u32>, g: GRef) -> u32 {
        let mut p = if self.is_cur(g.root, g.file) {
            0
        } else if g.root == site_root {
            let m = self.rust_meta(g.root);
            if site_crate.is_some() && m.crate_of_file(g.file) == site_crate {
                1
            } else {
                2
            }
        } else {
            3
        };
        if self.item(g).has(F_CFG_TEST) {
            p += 10;
        }
        p
    }

    pub fn site_crate(&self, site: &Site) -> Option<u32> {
        if site.node == NO_NODE {
            return None;
        }
        let c = self.rust_meta(site.root).mods[site.node as usize].crate_idx;
        if c == u32::MAX {
            None
        } else {
            Some(c)
        }
    }

    pub fn rank_refs(&self, site: &Site, mut v: Vec<GRef>) -> Vec<GRef> {
        let sc = self.site_crate(site);
        v.sort_by_key(|g| (self.proximity(site.root, sc, *g), g.root, g.file, g.item));
        v.dedup();
        v
    }

    /// Where the identifier token `ti` points, by scope. The flag says whether scope led there (true)
    /// or only the name did (false).
    pub fn rust_lookup(&self, cx: &Cx, site: &Site, ti: usize) -> (Vec<Hit>, bool) {
        let name = cx.text(ti).to_string();
        let mut hits: Vec<Hit> = Vec::new();
        if self.cur_root.is_some() {
            if let Some(g) = self.declared_at(cx.toks[ti].start) {
                return (vec![Hit::Def(Def::Item(g))], true);
            }
        }
        if RUST_KEYWORDS.contains(&name.as_str()) {
            return (hits, true);
        }
        // a macro call
        if cx.is_punct(ti + 1, b'!') && ti >= 1 && !cx.is_punct(ti - 1, b'.') {
            let mut v: Vec<GRef> = self.by_name_all(&name).into_iter().filter(|g| self.item(*g).kind == Kind::Macro).collect();
            v = self.rank_refs(site, v);
            return (v.into_iter().map(|g| Hit::Def(Def::Item(g))).collect(), false);
        }
        if ti >= 1 && cx.toks[ti - 1].kind == T::PathSep {
            let mut segs = vec![name.clone()];
            let mut k = ti;
            while k >= 2 && cx.toks[k - 1].kind == T::PathSep && cx.toks[k - 2].kind == T::Ident {
                segs.insert(0, cx.text(k - 2).to_string());
                k -= 2;
            }
            if site.node != NO_NODE {
                for d in self.path_defs(site.root, site.node, &segs, &site.self_ty, 0) {
                    hits.push(Hit::Def(d));
                }
            }
            if !hits.is_empty() {
                return (hits, true);
            }
            // the path leaves the index (a dependency not indexed, a generic): the name, ranked
            let owner = if segs.len() >= 2 { segs[segs.len() - 2].clone() } else { String::new() };
            let mut v = self.by_name_all(&name);
            v.retain(|g| !matches!(self.item(*g).kind, Kind::Field));
            let ranked = self.rank_refs(site, v);
            let (mut near, rest): (Vec<GRef>, Vec<GRef>) = ranked.into_iter().partition(|g| !owner.is_empty() && (self.container_of(*g).ends_with(&owner)));
            near.extend(rest);
            return (near.into_iter().map(|g| Hit::Def(Def::Item(g))).collect(), false);
        }
        if ti >= 1 && cx.is_punct(ti - 1, b'.') && !(ti >= 2 && cx.toks[ti - 2].kind == T::DotDot) {
            let locals = self.rust_locals_at(cx, site);
            if ti >= 2 {
                if let Some(ty) = self.rust_expr_type(cx, site, &locals, ti - 2, 0) {
                    let mut found = Vec::new();
                    for g in self.type_items_named(&ty) {
                        self.members_of(Def::Item(g), &name, &mut found);
                    }
                    if !found.is_empty() {
                        return (found.into_iter().map(Hit::Def).collect(), true);
                    }
                }
            }
            // unknown receiver: the methods and fields of that name, anywhere
            let mut v = self.by_name_all(&name);
            v.retain(|g| {
                let it = self.item(*g);
                it.kind == Kind::Field || (it.kind == Kind::Fn && it.parent != NO_PARENT)
            });
            let ranked = self.rank_refs(site, v);
            return (ranked.into_iter().map(|g| Hit::Def(Def::Item(g))).collect(), false);
        }
        // a bare name
        match name.as_str() {
            "self" | "Self" => {
                if !site.self_ty.is_empty() {
                    let v = self.type_items_named(&site.self_ty);
                    let v = self.rank_refs(site, v);
                    if !v.is_empty() {
                        return (v.into_iter().map(|g| Hit::Def(Def::Item(g))).collect(), true);
                    }
                }
            }
            "crate" if site.node != NO_NODE => {
                return (vec![Hit::Def(Def::Mod(site.root, self.top_of(site.root, site.node)))], true);
            }
            "super" if site.node != NO_NODE => {
                let p = self.rust_meta(site.root).mods[site.node as usize].parent;
                if p != NO_NODE {
                    return (vec![Hit::Def(Def::Mod(site.root, p))], true);
                }
            }
            _ => {}
        }
        let locals = self.rust_locals_at(cx, site);
        if let Some(l) = locals.iter().rev().find(|l| l.name == name && ((l.start as usize) <= cx.off || l.param)) {
            // the cursor on the binding itself still answers with the binding
            return (vec![Hit::Local(l.clone())], true);
        }
        // items inside the function bodies that hold the cursor
        {
            let mut cands = Vec::new();
            self.by_name_in(site.root, &name, &mut cands);
            for g in cands {
                if !self.is_cur(g.root, g.file) {
                    continue;
                }
                let it = self.item(g);
                if it.has(F_IN_BODY) && it.parent != NO_PARENT && site.chain.contains(&it.parent) && !matches!(it.kind, Kind::Field | Kind::Variant | Kind::Impl) {
                    hits.push(Hit::Def(Def::Item(g)));
                }
            }
            if !hits.is_empty() {
                return (hits, true);
            }
        }
        if site.node != NO_NODE {
            // `use` inside the function bodies that hold the cursor
            let s = self.cur.get();
            for u in s.uses.iter() {
                if u.parent != NO_PARENT && site.chain.contains(&u.parent) && s.items[u.parent as usize].kind == Kind::Fn && u.alias != 0 && s.strings.get(u.alias) == name.as_bytes() {
                    let mut defs = Vec::new();
                    self.resolve_use_path(site.root, site.node, &s.strings.text(u.path), 1, &mut defs);
                    for d in defs {
                        hits.push(Hit::Def(d));
                    }
                }
            }
            if hits.is_empty() {
                let mut defs = Vec::new();
                self.name_in_module(site.root, site.node, &name, 0, &mut defs);
                if defs.is_empty() {
                    defs = self.crate_named(site.root, site.node, &name);
                }
                hits.extend(defs.into_iter().map(Hit::Def));
            }
            if !hits.is_empty() {
                return (hits, true);
            }
        }
        let mut v = self.by_name_all(&name);
        let any_plain = v.iter().any(|g| !matches!(self.item(*g).kind, Kind::Field | Kind::Variant));
        if any_plain {
            v.retain(|g| !matches!(self.item(*g).kind, Kind::Field | Kind::Variant) && self.is_module_level(*g));
        }
        let ranked = self.rank_refs(site, v);
        (ranked.into_iter().map(|g| Hit::Def(Def::Item(g))).collect(), false)
    }

    /// The item of the buffer whose name starts at byte `start`: the cursor is on a declaration.
    pub fn declared_at(&self, start: u32) -> Option<GRef> {
        let s = self.cur.get();
        let i = s.items.iter().position(|it| it.name != 0 && it.name_start == start && it.kind != Kind::Impl)?;
        Some(GRef { root: self.cur_root.unwrap_or(0) as u32, file: self.cur_fid, item: i as u32 })
    }

    /// The item sits at the top of a file or directly in a module (not in an impl, trait, enum or body).
    pub fn is_module_level(&self, g: GRef) -> bool {
        let s = self.scan(g.root, g.file);
        let it = &s.items[g.item as usize];
        it.parent == NO_PARENT || s.items[it.parent as usize].kind == Kind::Mod
    }

    pub fn hit_location(&self, h: &Hit, exact: bool) -> Option<Location> {
        match h {
            Hit::Pkg(r, p) => self.pkg_location(*r, *p, exact),
            Hit::Local(l) => Some(Location { path: self.path.clone(), line: l.line, column: l.col, end_line: l.line, kind: LocKind::Local, name: l.name.clone(), container: String::new(), exact }),
            Hit::Def(Def::Item(g)) => Some(self.location_of(*g, exact)),
            Hit::Def(Def::Mod(r, n)) => {
                let node = &self.rust_meta(*r).mods[*n as usize];
                let (line, column, end_line) = if node.scope_item != NO_PARENT {
                    let it = &self.scan(*r, node.file).items[node.scope_item as usize];
                    (it.line, it.name_col as u32, it.line_end)
                } else {
                    (0, 0, 0)
                };
                Some(Location { path: self.file_path(*r, node.file), line, column, end_line, kind: LocKind::Module, name: node.name.clone(), container: self.rust_meta(*r).module_path(*n), exact })
            }
        }
    }
}
