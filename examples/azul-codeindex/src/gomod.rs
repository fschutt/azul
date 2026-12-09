//! The Go side of a root: `go.mod` (module path, `require`, `replace`), `go.work` (`use`),
//! packages by folder and `package` clause, and the import path of each package. The library
//! never runs `go`: what is not in an indexed root is not resolved (add the module cache or the
//! `vendor` folder as a root, or walk into `vendor/` with `include_vendor`).

use crate::cargo::{parent_dir_of, NO_NODE};
use crate::index::{FastMap, FileRec};
use crate::model::*;
use crate::walk::{FileEntry, FileKind};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GoModFile {
    pub module: String,
    pub go_version: String,
    pub requires: Vec<(String, String)>,
    /// (old path, new path or folder).
    pub replaces: Vec<(String, String)>,
}

fn unquote(s: &str) -> String {
    let s = s.trim();
    if s.len() >= 2 && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('`') && s.ends_with('`'))) {
        s[1..s.len() - 1].to_string()
    } else {
        s.to_string()
    }
}

fn strip_comment(line: &str) -> &str {
    match line.find("//") {
        Some(i) => &line[..i],
        None => line,
    }
}

/// Splits a line into words; quoted words keep their text.
fn words(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    for c in line.chars() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else {
                    cur.push(c);
                }
            }
            None => {
                if c == '"' || c == '`' {
                    quote = Some(c);
                } else if c.is_whitespace() {
                    if !cur.is_empty() {
                        out.push(std::mem::take(&mut cur));
                    }
                } else {
                    cur.push(c);
                }
            }
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Reads a `go.mod`. It never fails: what it does not understand is skipped.
pub fn parse_go_mod(text: &str) -> GoModFile {
    let mut f = GoModFile::default();
    let mut block: Option<String> = None;
    for raw in text.lines().take(100_000) {
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        if let Some(b) = &block {
            if line == ")" {
                block = None;
                continue;
            }
            let w = words(line);
            apply_directive(&mut f, b, &w);
            continue;
        }
        let w = words(line);
        if w.is_empty() {
            continue;
        }
        if w.len() == 2 && w[1] == "(" {
            block = Some(w[0].clone());
            continue;
        }
        apply_directive(&mut f, &w[0], &w[1..]);
    }
    f
}

fn apply_directive(f: &mut GoModFile, dir: &str, w: &[String]) {
    match dir {
        "module" => {
            if let Some(m) = w.first() {
                f.module = unquote(m);
            }
        }
        "go" => {
            if let Some(v) = w.first() {
                f.go_version = v.clone();
            }
        }
        "require" => {
            if w.len() >= 2 {
                f.requires.push((unquote(&w[0]), w[1].clone()));
            }
        }
        "replace" => {
            if let Some(i) = w.iter().position(|x| x == "=>") {
                if i >= 1 && i + 1 < w.len() {
                    f.replaces.push((unquote(&w[0]), unquote(&w[i + 1])));
                }
            }
        }
        _ => {}
    }
}

/// Reads a `go.work`: the folders of `use` and the `replace` directives.
pub fn parse_go_work(text: &str) -> (Vec<String>, Vec<(String, String)>) {
    let mut uses = Vec::new();
    let mut replaces = Vec::new();
    let mut block: Option<String> = None;
    for raw in text.lines().take(100_000) {
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        let w = words(line);
        let (dir, rest): (String, Vec<String>) = match &block {
            Some(b) => {
                if line == ")" {
                    block = None;
                    continue;
                }
                (b.clone(), w)
            }
            None => {
                if w.len() == 2 && w[1] == "(" {
                    block = Some(w[0].clone());
                    continue;
                }
                if w.is_empty() {
                    continue;
                }
                (w[0].clone(), w[1..].to_vec())
            }
        };
        match dir.as_str() {
            "use" => {
                if let Some(d) = rest.first() {
                    uses.push(d.clone());
                }
            }
            "replace" => {
                if let Some(i) = rest.iter().position(|x| x == "=>") {
                    if i >= 1 && i + 1 < rest.len() {
                        replaces.push((rest[0].clone(), rest[i + 1].clone()));
                    }
                }
            }
            _ => {}
        }
    }
    (uses, replaces)
}

#[derive(Clone, Debug)]
pub struct GoModule {
    pub path: String,
    /// The folder below the root of the index ("" for the root itself).
    pub dir: String,
    pub manifest_rel: String,
    pub go_version: String,
    pub requires: Vec<(String, String)>,
    /// (old path, folder below the root of the index, or the new import path).
    pub replaces: Vec<(String, String, bool)>,
    /// A `go.work` of the root lists this module.
    pub in_work: bool,
}

#[derive(Clone, Debug)]
pub struct GoPackage {
    pub dir: String,
    pub name: String,
    pub import_path: String,
    pub module: u32,
    pub files: Vec<u32>,
    /// The package of the `_test` files with a `foo_test` clause.
    pub external_test: bool,
}

#[derive(Clone, Debug, Default)]
pub struct GoMeta {
    pub modules: Vec<GoModule>,
    pub packages: Vec<GoPackage>,
    /// The package of each file of the root (`NO_NODE` for files that are not Go).
    pub file_pkg: Vec<u32>,
    pub work_uses: Vec<String>,
    /// Packages by folder.
    pub by_dir: FastMap<String, Vec<u32>>,
    /// Packages by import path.
    pub by_import: FastMap<String, Vec<u32>>,
}

/// `a/b/../c` as `a/c`.
fn join(dir: &str, p: &str) -> String {
    crate::cargo::join_rel(dir, p)
}

/// The import path of a folder inside `module`, or the vendor path for folders below `vendor/`.
fn import_path_of(module: Option<&GoModule>, dir: &str) -> String {
    if let Some(i) = dir.find("vendor/") {
        if i == 0 || dir.as_bytes()[i - 1] == b'/' {
            return dir[i + 7..].to_string();
        }
    }
    match module {
        Some(m) => {
            let rel = if m.dir.is_empty() { dir } else { dir.strip_prefix(m.dir.as_str()).unwrap_or(dir).trim_start_matches('/') };
            if rel.is_empty() {
                m.path.clone()
            } else if m.path.is_empty() {
                rel.to_string()
            } else {
                format!("{}/{}", m.path, rel)
            }
        }
        None => dir.to_string(),
    }
}

pub fn build(manifests: &[FileEntry], files: &[FileRec]) -> GoMeta {
    let mut meta = GoMeta { file_pkg: vec![NO_NODE; files.len()], ..GoMeta::default() };
    let mut work: Vec<String> = Vec::new();
    let mut work_dirs: Vec<String> = Vec::new();
    for m in manifests {
        match m.kind {
            FileKind::GoMod => {
                let Ok(text) = std::fs::read_to_string(&m.path) else { continue };
                let f = parse_go_mod(&text);
                let dir = parent_dir_of(&m.rel).to_string();
                let replaces = f
                    .replaces
                    .iter()
                    .map(|(old, new)| {
                        let local = new.starts_with("./") || new.starts_with("../") || new.starts_with('/');
                        (old.clone(), if local { join(&dir, new) } else { new.clone() }, local)
                    })
                    .collect();
                meta.modules.push(GoModule { path: f.module, dir, manifest_rel: m.rel.clone(), go_version: f.go_version, requires: f.requires, replaces, in_work: false });
            }
            FileKind::GoWork => {
                let Ok(text) = std::fs::read_to_string(&m.path) else { continue };
                let (uses, _) = parse_go_work(&text);
                let dir = parent_dir_of(&m.rel).to_string();
                for u in uses {
                    work_dirs.push(join(&dir, &u));
                    work.push(u);
                }
            }
            _ => {}
        }
    }
    for m in meta.modules.iter_mut() {
        m.in_work = work_dirs.iter().any(|d| *d == m.dir);
    }
    meta.work_uses = work;
    // deepest module first, so a file finds its own module
    let mut order: Vec<usize> = (0..meta.modules.len()).collect();
    order.sort_by_key(|i| std::cmp::Reverse(meta.modules[*i].dir.len()));
    let module_of = |dir: &str, meta: &GoMeta| -> Option<u32> {
        for i in &order {
            let md = &meta.modules[*i].dir;
            if md.is_empty() || dir == md.as_str() || (dir.len() > md.len() && dir.starts_with(md.as_str()) && dir.as_bytes()[md.len()] == b'/') {
                return Some(*i as u32);
            }
        }
        None
    };
    let mut key_to_pkg: FastMap<(String, String), u32> = FastMap::default();
    for (fid, f) in files.iter().enumerate() {
        if f.removed || f.scan.lang != Lang::Go {
            continue;
        }
        let dir = parent_dir_of(&f.rel).to_string();
        let mut name = if f.scan.package != 0 { f.scan.strings.text(f.scan.package) } else { String::new() };
        if name.is_empty() {
            name = dir.rsplit('/').next().unwrap_or("").to_string();
        }
        let key = (dir.clone(), name.clone());
        let pid = match key_to_pkg.get(&key) {
            Some(p) => *p,
            None => {
                let mi = module_of(&dir, &meta);
                let ip = import_path_of(mi.map(|i| &meta.modules[i as usize]), &dir);
                let external_test = name.ends_with("_test") && f.rel.ends_with("_test.go");
                let ip = if external_test { format!("{}_test", ip) } else { ip };
                let p = meta.packages.len() as u32;
                meta.packages.push(GoPackage { dir: dir.clone(), name: name.clone(), import_path: ip, module: mi.unwrap_or(NO_NODE), files: Vec::new(), external_test });
                meta.by_dir.entry(dir).or_default().push(p);
                key_to_pkg.insert(key, p);
                p
            }
        };
        meta.packages[pid as usize].files.push(fid as u32);
        meta.file_pkg[fid] = pid;
    }
    for (i, p) in meta.packages.iter().enumerate() {
        meta.by_import.entry(p.import_path.clone()).or_default().push(i as u32);
    }
    meta
}

/// A hash of what decides the package of a file: its package clause.
pub fn package_signature(scan: &FileScan) -> u64 {
    if scan.package == 0 {
        0
    } else {
        crate::hash::hash64(scan.strings.get(scan.package), 7)
    }
}

/// The name a package gets in an import when the import has no name: the last element of the path,
/// without a version suffix (`/v2`, `.v3`) and without a `go-` prefix.
pub fn default_import_name(path: &str) -> String {
    let mut parts: Vec<&str> = path.split('/').collect();
    while parts.len() > 1 {
        let last = parts[parts.len() - 1];
        let is_ver = last.len() >= 2 && last.starts_with('v') && last[1..].bytes().all(|b| b.is_ascii_digit());
        if is_ver {
            parts.pop();
        } else {
            break;
        }
    }
    let mut n = parts.last().copied().unwrap_or("").to_string();
    if let Some(i) = n.rfind(".v") {
        if n[i + 2..].bytes().all(|b| b.is_ascii_digit()) && i + 2 < n.len() {
            n.truncate(i);
        }
    }
    if let Some(r) = n.strip_prefix("go-") {
        n = r.to_string();
    }
    n.replace('-', "_")
}

#[cfg(test)]
#[path = "gomod_test.rs"]
mod tests;
