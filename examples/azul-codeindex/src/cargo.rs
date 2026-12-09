//! The Rust side of a root: the crates (from `Cargo.toml`, or from `cargo metadata` when the
//! caller gives its output), their targets and path dependencies, `Cargo.lock` (names and
//! versions), and the module tree of every target (`mod x;`, `mod.rs`, `lib.rs`, `main.rs`,
//! `#[path]`). A file that no target reaches gets a module of its own (`orphan`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::index::{FastMap, FileRec};
use crate::model::*;
use crate::toml::{self, Toml, Value};
use crate::walk::{FileEntry, FileKind};

pub const NO_NODE: u32 = u32::MAX;
const MAX_MODS_PER_ROOT: usize = 500_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DepKind {
    Normal,
    Dev,
    Build,
}

#[derive(Clone, Debug)]
pub struct DepInfo {
    /// The name the code uses (a rename applied, `-` as `_`).
    pub ident: String,
    /// The package name in the manifest.
    pub package: String,
    /// The folder of a path dependency, absolute.
    pub path: Option<PathBuf>,
    pub kind: DepKind,
    /// The crate this dependency is, when it is in the index: (root, crate).
    pub target: Option<(u32, u32)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetKind {
    Lib,
    Bin,
    Example,
    Test,
    Bench,
    Build,
}

#[derive(Clone, Debug)]
pub struct TargetInfo {
    pub name: String,
    pub kind: TargetKind,
    /// The path of the root file, below the root of the index.
    pub src_rel: String,
    /// The file in the index.
    pub file: Option<u32>,
    /// The module node of the root file.
    pub node: u32,
}

#[derive(Clone, Debug)]
pub struct CrateInfo {
    pub name: String,
    /// The name in paths (`-` as `_`).
    pub ident: String,
    pub version: String,
    /// The folder of the crate below the root of the index ("" for the root itself).
    pub dir: String,
    pub manifest_rel: String,
    pub edition: u16,
    pub deps: Vec<DepInfo>,
    pub features: Vec<String>,
    /// The targets the manifest names (or `cargo metadata` named), before the files are known.
    pub declared: Vec<(String, TargetKind, String)>,
    /// The targets come from `cargo metadata`: nothing more is looked for.
    pub exact: bool,
    pub targets: Vec<TargetInfo>,
}

#[derive(Clone, Debug)]
pub struct ModNode {
    pub name: String,
    pub crate_idx: u32,
    pub parent: u32,
    pub file: u32,
    /// The inline `mod x { }` item whose items are this module's; `NO_PARENT` for a whole file.
    pub scope_item: u32,
    /// Where the module is declared: the file and the `mod` item (`NO_PARENT` for a target root).
    pub decl_file: u32,
    pub decl_item: u32,
    pub children: Vec<(String, u32)>,
    pub orphan: bool,
    pub cfg_test: bool,
}

#[derive(Clone, Debug, Default)]
pub struct RustMeta {
    pub crates: Vec<CrateInfo>,
    pub mods: Vec<ModNode>,
    /// The module of each file of the root (`NO_NODE` for files that are not Rust).
    pub file_node: Vec<u32>,
    /// `Cargo.lock` of the root: (name, version).
    pub lock: Vec<(String, String)>,
}

/// `a/b/../c` as `a/c`; `./x` as `x`.
pub fn join_rel(dir: &str, p: &str) -> String {
    let mut parts: Vec<&str> = if dir.is_empty() { Vec::new() } else { dir.split('/').collect() };
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

/// `a/b/../c` as `a/c` for absolute or relative paths, without touching the disk.
pub fn normalize_path(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in p.components() {
        match comp {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            c => out.push(c.as_os_str()),
        }
    }
    out
}

pub fn parent_dir_of(rel: &str) -> &str {
    parent_dir(rel)
}

fn parent_dir(rel: &str) -> &str {
    match rel.rfind('/') {
        Some(i) => &rel[..i],
        None => "",
    }
}

fn file_stem(rel: &str) -> &str {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    name.strip_suffix(".rs").unwrap_or(name)
}

fn ident_of(name: &str) -> String {
    name.replace('-', "_")
}

fn edition_of(v: Option<&Value>, ws: u16) -> u16 {
    match v {
        Some(Value::Str(s)) => s.parse().unwrap_or(2021),
        Some(Value::Int(n)) => (*n).clamp(0, 9999) as u16,
        _ => ws,
    }
}

/// What a dependency entry says: the package name when renamed, a path, `workspace = true`.
fn dep_from_fields(ident: &str, get: &dyn Fn(&str) -> Option<Value>, kind: DepKind, ws: &HashMap<String, (String, Option<String>)>, crate_dir_abs: &Path) -> DepInfo {
    let mut package = ident.to_string();
    let mut dpath: Option<PathBuf> = None;
    if let Some(Value::Str(p)) = get("package") {
        package = p;
    }
    if let Some(Value::Str(p)) = get("path") {
        dpath = Some(crate_dir_abs.join(p));
    }
    if let Some(Value::Bool(true)) = get("workspace") {
        if let Some((p, wp)) = ws.get(ident) {
            package = p.clone();
            if let Some(wp) = wp {
                dpath = Some(PathBuf::from(wp));
            }
        }
    }
    DepInfo { ident: ident_of(ident), package, path: dpath, kind, target: None }
}

/// The dependencies in a `[dependencies]`-like table: `a = "1"`, `a = { path = ".." }`,
/// `a.workspace = true` and `[dependencies.a]`.
fn deps_of(t: &Toml, path: &[&str], kind: DepKind, ws: &HashMap<String, (String, Option<String>)>, crate_dir_abs: &Path, out: &mut Vec<DepInfo>) {
    if let Some(tab) = t.table(path) {
        let mut dotted: Vec<String> = Vec::new();
        for (k, v) in &tab.entries {
            if let Some((name, _)) = k.split_once('.') {
                if !dotted.iter().any(|d| d == name) {
                    dotted.push(name.to_string());
                    let prefix = format!("{}.", name);
                    let fields: Vec<(String, Value)> = tab.entries.iter().filter_map(|(k2, v2)| k2.strip_prefix(prefix.as_str()).map(|r| (r.to_string(), v2.clone()))).collect();
                    out.push(dep_from_fields(name, &|f| fields.iter().find(|(k3, _)| k3 == f).map(|(_, v3)| v3.clone()), kind, ws, crate_dir_abs));
                }
                continue;
            }
            out.push(dep_from_fields(k, &|f| v.get(f).cloned(), kind, ws, crate_dir_abs));
        }
    }
    for sub in t.tables.iter().filter(|x| x.path.len() == path.len() + 1 && x.path.iter().zip(path).all(|(a, b)| a == b)) {
        let name = sub.path[path.len()].clone();
        out.push(dep_from_fields(&name, &|f| sub.get(f).cloned(), kind, ws, crate_dir_abs));
    }
}

fn read_lock(root: &Path) -> Vec<(String, String)> {
    let Ok(text) = std::fs::read_to_string(root.join("Cargo.lock")) else { return Vec::new() };
    let mut out = Vec::new();
    let mut name: Option<String> = None;
    for line in text.lines() {
        if let Some(r) = line.strip_prefix("name = \"") {
            name = r.strip_suffix('"').map(|s| s.to_string());
        } else if let Some(r) = line.strip_prefix("version = \"") {
            if let (Some(n), Some(v)) = (name.take(), r.strip_suffix('"')) {
                out.push((n, v.to_string()));
            }
        }
    }
    out
}

/// What the builder needs to know about the files of a root.
pub struct FileSet<'a> {
    pub files: &'a [FileRec],
    pub by_rel: &'a FastMap<String, u32>,
}

impl<'a> FileSet<'a> {
    fn id(&self, rel: &str) -> Option<u32> {
        let id = *self.by_rel.get(rel)?;
        let f = self.files.get(id as usize)?;
        if f.removed || f.scan.lang != Lang::Rust {
            return None;
        }
        Some(id)
    }
}

/// The target sources of `cargo metadata --no-deps --format-version=1` by manifest path below the
/// root of the index: (target name, kind, source path below the root).
pub type JsonTargets = HashMap<String, Vec<(String, TargetKind, String)>>;

/// The targets in the output of `cargo metadata --no-deps --format-version=1`, by manifest path
/// below `root`. Text that is not that output gives an empty map (the manifests are read instead).
pub fn targets_from_metadata(text: &str, root: &Path) -> JsonTargets {
    let mut out: JsonTargets = HashMap::new();
    let Ok(j) = crate::json::parse(text) else { return out };
    for p in j.get_arr("packages").unwrap_or(&[]) {
        let Some(mp) = p.get_str("manifest_path") else { continue };
        let Ok(rel) = Path::new(mp).strip_prefix(root) else { continue };
        let Some(rel) = rel.to_str() else { continue };
        let mut v = Vec::new();
        for t in p.get_arr("targets").unwrap_or(&[]) {
            let (Some(name), Some(src)) = (t.get_str("name"), t.get_str("src_path")) else { continue };
            let Ok(srel) = Path::new(src).strip_prefix(root) else { continue };
            let Some(srel) = srel.to_str() else { continue };
            let kinds: Vec<&str> = t.get_arr("kind").unwrap_or(&[]).iter().filter_map(|k| k.as_str()).collect();
            let has = |k: &str| kinds.iter().any(|x| *x == k);
            let kind = if has("bin") {
                TargetKind::Bin
            } else if has("example") {
                TargetKind::Example
            } else if has("test") {
                TargetKind::Test
            } else if has("bench") {
                TargetKind::Bench
            } else if has("custom-build") {
                TargetKind::Build
            } else {
                TargetKind::Lib
            };
            v.push((name.to_string(), kind, srel.replace('\\', "/")));
        }
        out.insert(rel.replace('\\', "/"), v);
    }
    out
}

/// Reads the manifests of a root: the crates, their dependencies and their declared targets. The
/// module trees are built apart (`build_trees`) because they change with every file that comes or goes.
pub fn read_crates(root: &Path, manifests: &[FileEntry], json_targets: &JsonTargets) -> (Vec<CrateInfo>, Vec<(String, String)>) {
    let manifests_read: Vec<(String, Toml)> = manifests
        .iter()
        .filter(|m| m.kind == FileKind::CargoToml)
        .filter_map(|m| std::fs::read_to_string(&m.path).ok().map(|t| (m.rel.clone(), toml::parse(&t))))
        .collect();
    // workspace-level values: the edition and the dependency table
    let mut ws_edition = 2021u16;
    let mut ws_deps: HashMap<String, (String, Option<String>)> = HashMap::new();
    for (rel, t) in &manifests_read {
        if let Some(p) = t.table(&["workspace", "package"]) {
            ws_edition = edition_of(p.get("edition"), ws_edition);
        }
        if let Some(d) = t.table(&["workspace", "dependencies"]) {
            let dir_abs = root.join(parent_dir(rel));
            for (k, v) in &d.entries {
                let name = k.split_once('.').map(|(n, _)| n).unwrap_or(k.as_str());
                let package = v.get("package").and_then(|x| x.as_str()).unwrap_or(name).to_string();
                let path = v.get("path").and_then(|x| x.as_str()).map(|p| dir_abs.join(p).to_string_lossy().to_string());
                ws_deps.insert(name.to_string(), (package, path));
            }
        }
    }
    let mut crates = Vec::new();
    for (rel, t) in &manifests_read {
        let Some(p) = t.table(&["package"]) else { continue };
        let Some(name) = p.str("name") else { continue };
        let dir = parent_dir(rel).to_string();
        let dir_abs = root.join(&dir);
        let edition = if p.get("edition").is_some() || p.get("edition.workspace").is_some() { edition_of(p.get("edition"), ws_edition) } else { 2015 };
        let version = p.str("version").unwrap_or("").to_string();
        let mut deps = Vec::new();
        deps_of(t, &["dependencies"], DepKind::Normal, &ws_deps, &dir_abs, &mut deps);
        deps_of(t, &["dev-dependencies"], DepKind::Dev, &ws_deps, &dir_abs, &mut deps);
        deps_of(t, &["build-dependencies"], DepKind::Build, &ws_deps, &dir_abs, &mut deps);
        for tt in t.tables.iter().filter(|x| x.path.first().map(|s| s.as_str()) == Some("target") && x.path.len() == 3) {
            let kind = match tt.path[2].as_str() {
                "dependencies" => DepKind::Normal,
                "dev-dependencies" => DepKind::Dev,
                "build-dependencies" => DepKind::Build,
                _ => continue,
            };
            let path: Vec<&str> = tt.path.iter().map(|s| s.as_str()).collect();
            deps_of(t, &path, kind, &ws_deps, &dir_abs, &mut deps);
        }
        let features: Vec<String> = t.table(&["features"]).map(|f| f.entries.iter().map(|(k, _)| k.clone()).collect()).unwrap_or_default();
        let mut declared: Vec<(String, TargetKind, String)> = Vec::new();
        let exact = json_targets.get(&join_rel(&dir, "Cargo.toml")).cloned();
        let is_exact = exact.is_some();
        if let Some(jt) = exact {
            declared = jt;
        } else {
            let lib_path = t.table(&["lib"]).and_then(|l| l.str("path")).unwrap_or("src/lib.rs");
            let lib_name = t.table(&["lib"]).and_then(|l| l.str("name")).unwrap_or(name);
            declared.push((lib_name.to_string(), TargetKind::Lib, join_rel(&dir, lib_path)));
            for b in t.all(&["bin"]) {
                let bn = b.str("name").unwrap_or(name);
                let bp = b.str("path").map(|s| s.to_string()).unwrap_or_else(|| if bn == name { "src/main.rs".to_string() } else { format!("src/bin/{}.rs", bn) });
                declared.push((bn.to_string(), TargetKind::Bin, join_rel(&dir, &bp)));
            }
            for (sec, kind) in [("example", TargetKind::Example), ("test", TargetKind::Test), ("bench", TargetKind::Bench)] {
                for x in t.all(&[sec]) {
                    if let (Some(n), Some(pth)) = (x.str("name"), x.str("path")) {
                        declared.push((n.to_string(), kind, join_rel(&dir, pth)));
                    }
                }
            }
            let build_rs = p.str("build").unwrap_or("build.rs");
            declared.push(("build-script".to_string(), TargetKind::Build, join_rel(&dir, build_rs)));
        }
        crates.push(CrateInfo { name: name.to_string(), ident: ident_of(name), version, dir, manifest_rel: rel.clone(), edition, deps, features, declared, exact: is_exact, targets: Vec::new() });
    }
    (crates, read_lock(root))
}

/// The targets a crate has beyond the declared ones: `src/main.rs`, `src/bin/`, `examples/`,
/// `tests/` and `benches/` (Cargo finds them by name).
fn discover(c: &CrateInfo, by_dir: &HashMap<&str, Vec<&str>>) -> Vec<(String, TargetKind, String)> {
    let mut out = Vec::new();
    if c.exact {
        return out;
    }
    out.push((c.name.clone(), TargetKind::Bin, join_rel(&c.dir, "src/main.rs")));
    for (sub, kind) in [("src/bin", TargetKind::Bin), ("examples", TargetKind::Example), ("tests", TargetKind::Test), ("benches", TargetKind::Bench)] {
        let d = join_rel(&c.dir, sub);
        if let Some(list) = by_dir.get(d.as_str()) {
            for f in list {
                out.push((file_stem(f).to_string(), kind, f.to_string()));
            }
        }
        let prefix = format!("{}/", d);
        for (dname, list) in by_dir.iter() {
            if let Some(rest) = dname.strip_prefix(prefix.as_str()) {
                if !rest.contains('/') {
                    for f in list {
                        if f.ends_with("/main.rs") {
                            out.push((rest.to_string(), kind, f.to_string()));
                        }
                    }
                }
            }
        }
    }
    out
}

/// Builds the module trees of all crates over the files of the root.
pub fn build_trees(crates: &mut Vec<CrateInfo>, lock: Vec<(String, String)>, fs: &FileSet) -> RustMeta {
    let mut by_dir: HashMap<&str, Vec<&str>> = HashMap::new();
    for f in fs.files.iter().filter(|f| !f.removed && f.scan.lang == Lang::Rust) {
        by_dir.entry(parent_dir(&f.rel)).or_default().push(&f.rel);
    }
    for c in crates.iter_mut() {
        let mut all = c.declared.clone();
        all.extend(discover(c, &by_dir));
        c.targets.clear();
        for (name, kind, src) in all {
            if c.targets.iter().any(|t: &TargetInfo| t.src_rel == src) {
                continue;
            }
            let file = fs.id(&src);
            if file.is_some() {
                c.targets.push(TargetInfo { name, kind, src_rel: src, file, node: NO_NODE });
            }
        }
    }
    let mut meta = RustMeta { crates: std::mem::take(crates), mods: Vec::new(), file_node: vec![NO_NODE; fs.files.len()], lock };
    let mut b = TreeBuilder { fs, meta: &mut meta, visited: vec![false; fs.files.len()] };
    for ci in 0..b.meta.crates.len() {
        for ti in 0..b.meta.crates[ci].targets.len() {
            let (file, name) = {
                let t = &b.meta.crates[ci].targets[ti];
                (t.file, t.name.clone())
            };
            let Some(file) = file else { continue };
            if b.visited[file as usize] {
                // a file that is the root of two targets keeps its first tree
                b.meta.crates[ci].targets[ti].node = b.meta.file_node[file as usize];
                continue;
            }
            let node = b.tree(ci as u32, &name, file);
            b.meta.crates[ci].targets[ti].node = node;
        }
    }
    // files no target reaches: one module each, in the crate whose folder holds them
    let mut dirs: Vec<(usize, usize)> = b.meta.crates.iter().enumerate().map(|(i, c)| (i, c.dir.len())).collect();
    dirs.sort_by_key(|(_, l)| std::cmp::Reverse(*l));
    for fid in 0..fs.files.len() {
        let f = &fs.files[fid];
        if f.removed || f.scan.lang != Lang::Rust || b.meta.file_node[fid] != NO_NODE {
            continue;
        }
        if b.meta.mods.len() >= MAX_MODS_PER_ROOT {
            break;
        }
        let mut ci = u32::MAX;
        for (i, _) in &dirs {
            let d = &b.meta.crates[*i].dir;
            if d.is_empty() || f.rel.starts_with(&format!("{}/", d)) {
                ci = *i as u32;
                break;
            }
        }
        let n = b.meta.mods.len() as u32;
        b.meta.mods.push(ModNode { name: file_stem(&f.rel).to_string(), crate_idx: ci, parent: NO_NODE, file: fid as u32, scope_item: NO_PARENT, decl_file: fid as u32, decl_item: NO_PARENT, children: Vec::new(), orphan: true, cfg_test: false });
        b.meta.file_node[fid] = n;
    }
    meta
}

struct TreeBuilder<'a, 'b> {
    fs: &'a FileSet<'a>,
    meta: &'b mut RustMeta,
    visited: Vec<bool>,
}

impl<'a, 'b> TreeBuilder<'a, 'b> {
    fn tree(&mut self, crate_idx: u32, name: &str, file: u32) -> u32 {
        let n = self.meta.mods.len() as u32;
        self.meta.mods.push(ModNode { name: name.to_string(), crate_idx, parent: NO_NODE, file, scope_item: NO_PARENT, decl_file: file, decl_item: NO_PARENT, children: Vec::new(), orphan: false, cfg_test: false });
        self.visited[file as usize] = true;
        self.meta.file_node[file as usize] = n;
        let rel = self.fs.files[file as usize].rel.clone();
        // a crate root or a mod.rs holds its children's files next to itself; foo.rs holds them in foo/
        let children_dir = parent_dir(&rel).to_string();
        self.expand(n, file, NO_PARENT, &children_dir, &children_dir, 0);
        n
    }

    /// The `mod` items of `file` whose parent is `scope`. `children_dir` is where `mod x;` looks,
    /// `path_dir` is where `#[path]` is relative to.
    fn expand(&mut self, node: u32, file: u32, scope: u32, children_dir: &str, path_dir: &str, depth: u32) {
        if depth > 128 || self.meta.mods.len() >= MAX_MODS_PER_ROOT {
            return;
        }
        let fr = &self.fs.files[file as usize];
        let mods: Vec<(u32, String, bool, bool, Option<String>, bool)> = fr
            .scan
            .items
            .iter()
            .enumerate()
            .filter(|(_, it)| it.kind == Kind::Mod && it.parent == scope)
            .map(|(i, it)| (i as u32, fr.scan.strings.text(it.name), it.has(F_HAS_BODY), it.has(F_PATH_ATTR), if it.has(F_PATH_ATTR) { Some(fr.scan.strings.text(it.extra)) } else { None }, it.has(F_CFG_TEST)))
            .collect();
        let crate_idx = self.meta.mods[node as usize].crate_idx;
        for (i, name, inline, has_path, path, cfg_test) in mods {
            if inline {
                let n = self.meta.mods.len() as u32;
                self.meta.mods.push(ModNode { name: name.clone(), crate_idx, parent: node, file, scope_item: i, decl_file: file, decl_item: i, children: Vec::new(), orphan: false, cfg_test });
                self.meta.mods[node as usize].children.push((name.clone(), n));
                let cd = join_rel(children_dir, &name);
                let pd = join_rel(path_dir, &name);
                self.expand(n, file, i, &cd, &pd, depth + 1);
                continue;
            }
            let cands: Vec<String> = if has_path {
                match path {
                    Some(p) => vec![join_rel(path_dir, &p)],
                    None => Vec::new(),
                }
            } else {
                vec![join_rel(children_dir, &format!("{}.rs", name)), join_rel(children_dir, &format!("{}/mod.rs", name))]
            };
            let mut found: Option<(u32, String)> = None;
            for c in cands {
                if let Some(id) = self.fs.id(&c) {
                    found = Some((id, c));
                    break;
                }
            }
            let Some((child_file, child_rel)) = found else { continue };
            if self.visited[child_file as usize] {
                continue;
            }
            self.visited[child_file as usize] = true;
            let n = self.meta.mods.len() as u32;
            self.meta.mods.push(ModNode { name: name.clone(), crate_idx, parent: node, file: child_file, scope_item: NO_PARENT, decl_file: file, decl_item: i, children: Vec::new(), orphan: false, cfg_test });
            self.meta.file_node[child_file as usize] = n;
            self.meta.mods[node as usize].children.push((name.clone(), n));
            let base = parent_dir(&child_rel).to_string();
            let cd = if has_path || child_rel.ends_with("/mod.rs") { base.clone() } else { join_rel(&base, file_stem(&child_rel)) };
            self.expand(n, child_file, NO_PARENT, &cd, &base, depth + 1);
        }
    }
}

/// A hash of the module structure of a scan: when it changes, the module trees are built again.
pub fn mod_signature(scan: &FileScan) -> u64 {
    let mut h = 0x9E37_79B9_7F4A_7C15u64;
    for (i, it) in scan.items.iter().enumerate() {
        if it.kind != Kind::Mod {
            continue;
        }
        let name = scan.strings.get(it.name);
        h = crate::hash::hash64(name, h ^ ((i as u64) << 20) ^ ((it.flags & (F_HAS_BODY | F_PATH_ATTR | F_CFG_TEST)) as u64) ^ ((it.parent as u64) << 40));
        if it.has(F_PATH_ATTR) {
            h = crate::hash::hash64(scan.strings.get(it.extra), h);
        }
    }
    h
}

impl RustMeta {
    /// The path of a module from its crate root: `crate::a::b`.
    pub fn module_path(&self, node: u32) -> String {
        let mut names: Vec<&str> = Vec::new();
        let mut n = node;
        let mut guard = 0;
        while n != NO_NODE && guard < 256 {
            let m = &self.mods[n as usize];
            if m.parent == NO_NODE {
                break;
            }
            names.push(&m.name);
            n = m.parent;
            guard += 1;
        }
        names.reverse();
        let mut s = String::from("crate");
        for x in names {
            s.push_str("::");
            s.push_str(x);
        }
        s
    }

    /// The crate of file `fid`, when it has one.
    pub fn crate_of_file(&self, fid: u32) -> Option<u32> {
        let n = *self.file_node.get(fid as usize)?;
        if n == NO_NODE {
            return None;
        }
        let c = self.mods[n as usize].crate_idx;
        if c == u32::MAX {
            None
        } else {
            Some(c)
        }
    }

    /// The innermost module that holds byte `offset` of file `fid`.
    pub fn module_at(&self, files: &[FileRec], fid: u32, offset: u32) -> u32 {
        let Some(&top) = self.file_node.get(fid as usize) else { return NO_NODE };
        let mut node = top;
        if node == NO_NODE {
            return NO_NODE;
        }
        let f = &files[fid as usize];
        loop {
            let mut next = None;
            for (_, c) in &self.mods[node as usize].children {
                let cn = &self.mods[*c as usize];
                if cn.file == fid && cn.scope_item != NO_PARENT {
                    let it = &f.scan.items[cn.scope_item as usize];
                    if it.start <= offset && offset < it.end {
                        next = Some(*c);
                        break;
                    }
                }
            }
            match next {
                Some(c) => node = c,
                None => return node,
            }
        }
    }
}

#[cfg(test)]
#[path = "cargo_test.rs"]
mod tests;
