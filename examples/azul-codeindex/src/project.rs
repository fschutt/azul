//! What the index knows about the project of a file, for the commands AzCode starts: the kind
//! (Rust or Go), the folder to start in, and the test that holds the cursor.

use std::path::{Path, PathBuf};

use crate::cargo::{parent_dir_of, NO_NODE};
use crate::command::{CargoTarget, ProjectKind, TestTarget};
use crate::index::Index;
use crate::model::*;
use crate::query::*;
use crate::tok::T;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectInfo {
    pub kind: ProjectKind,
    /// The folder of `Cargo.toml` or `go.mod`: where the commands run.
    pub dir: PathBuf,
    /// The crate name, or the Go module path.
    pub name: String,
}

impl Index {
    /// The project of a file: by the crate or Go module that holds it. For a file that is no
    /// source (a README, a manifest), the nearest folder up the tree with a `Cargo.toml` or `go.mod`.
    pub fn project_of(&self, path: &Path) -> Option<ProjectInfo> {
        let (ri, rel) = self.locate(path)?;
        let root = &self.roots[ri];
        match crate::index::lang_of_path(path) {
            Some(Lang::Rust) => {
                if let Some(fid) = root.by_rel.get(&rel) {
                    if let Some(c) = root.rust.crate_of_file(*fid) {
                        let c = &root.rust.crates[c as usize];
                        return Some(ProjectInfo { kind: ProjectKind::Rust, dir: root.path.join(&c.dir), name: c.name.clone() });
                    }
                }
            }
            Some(Lang::Go) => {
                if let Some(fid) = root.by_rel.get(&rel) {
                    let p = *root.go.file_pkg.get(*fid as usize)?;
                    if p != NO_NODE {
                        let pk = &root.go.packages[p as usize];
                        if pk.module != NO_NODE {
                            let m = &root.go.modules[pk.module as usize];
                            return Some(ProjectInfo { kind: ProjectKind::Go, dir: root.path.join(&m.dir), name: m.path.clone() });
                        }
                    }
                }
            }
            None => {}
        }
        // the nearest manifest up the tree
        let mut dir = parent_dir_of(&rel).to_string();
        loop {
            for m in &root.manifests {
                if parent_dir_of(&m.rel) == dir {
                    match m.kind {
                        crate::walk::FileKind::CargoToml => {
                            let name = root.rust.crates.iter().find(|c| c.dir == dir).map(|c| c.name.clone()).unwrap_or_default();
                            return Some(ProjectInfo { kind: ProjectKind::Rust, dir: root.path.join(&dir), name });
                        }
                        crate::walk::FileKind::GoMod => {
                            let name = root.go.modules.iter().find(|g| g.dir == dir).map(|g| g.path.clone()).unwrap_or_default();
                            return Some(ProjectInfo { kind: ProjectKind::Go, dir: root.path.join(&dir), name });
                        }
                        _ => {}
                    }
                }
            }
            if dir.is_empty() {
                return None;
            }
            dir = parent_dir_of(&dir).to_string();
        }
    }

    /// The test at `line` of the buffer: the test function that holds the line, else the `mod
    /// tests` that holds it, else the tests of the whole file. Rust gives the module path and the
    /// cargo target; Go gives the package pattern (relative to the folder of `go.mod`) and the
    /// test name, with `/sub` for a `t.Run("sub", ..)` that holds the line.
    pub fn test_at(&self, path: &Path, line: u32, text: &str) -> Option<TestTarget> {
        let v = View::new(self, path, text);
        let off = line_start_offset(text, line).unwrap_or(text.len());
        // the first non-blank byte of the line, so the line's own item holds it
        let off = off + text.as_bytes()[off.min(text.len())..].iter().take_while(|b| **b == b' ' || **b == b'\t').count();
        match v.lang {
            Lang::Rust => self.rust_test_at(&v, off),
            Lang::Go => self.go_test_at(&v, text, off),
        }
    }

    fn rust_test_at(&self, v: &View, off: usize) -> Option<TestTarget> {
        let site = v.rust_site(off);
        let s = v.cur.get();
        let ri = v.cur_root?;
        let m = &self.roots[ri].rust;
        let mut name = String::new();
        for c in &site.chain {
            let it = &s.items[*c as usize];
            if it.kind == Kind::Fn && it.has(F_TEST_FN) {
                name = s.strings.text(it.name);
            }
        }
        let mut target = CargoTarget::Any;
        let mut package = None;
        let mut path: Vec<String> = Vec::new();
        if site.node != NO_NODE {
            let mp = m.module_path(site.node);
            path = mp.split("::").filter(|x| *x != "crate").map(|x| x.to_string()).collect();
            // the target whose tree holds the module
            let mut top = site.node;
            let mut guard = 0;
            while m.mods[top as usize].parent != NO_NODE && guard < 256 {
                top = m.mods[top as usize].parent;
                guard += 1;
            }
            let ci = m.mods[site.node as usize].crate_idx;
            if ci != u32::MAX {
                let c = &m.crates[ci as usize];
                package = Some(c.name.clone());
                if let Some(t) = c.targets.iter().find(|t| t.node == top) {
                    target = match t.kind {
                        crate::cargo::TargetKind::Lib => CargoTarget::Lib,
                        crate::cargo::TargetKind::Bin => CargoTarget::Bin(t.name.clone()),
                        crate::cargo::TargetKind::Example => CargoTarget::Example(t.name.clone()),
                        crate::cargo::TargetKind::Test => CargoTarget::IntegrationTest(t.name.clone()),
                        _ => CargoTarget::Any,
                    };
                }
            }
        }
        // an integration test file is its own crate root: the module path starts below it
        let exact = !name.is_empty();
        Some(TestTarget { package, target, path, name, exact })
    }

    fn go_test_at(&self, v: &View, text: &str, off: usize) -> Option<TestTarget> {
        let site = v.go_site(off);
        let s = v.cur.get();
        let ri = v.cur_root?;
        let root = &self.roots[ri];
        // the package pattern, relative to the folder of go.mod
        let dir = parent_dir_of(&v.rel).to_string();
        let mod_dir = site.pkgs.first().and_then(|p| {
            let pk = &root.go.packages[*p as usize];
            if pk.module == NO_NODE {
                None
            } else {
                Some(root.go.modules[pk.module as usize].dir.clone())
            }
        });
        let rel = match &mod_dir {
            Some(md) if md.is_empty() => dir.clone(),
            Some(md) => dir.strip_prefix(md.as_str()).unwrap_or(&dir).trim_start_matches('/').to_string(),
            None => dir.clone(),
        };
        let package = if rel.is_empty() { ".".to_string() } else { format!("./{}", rel) };
        let mut name = String::new();
        if let Some(f) = site.fn_item {
            let it = s.items[f as usize];
            if it.kind == Kind::Fn && it.has(F_TEST_FN) {
                name = s.strings.text(it.name);
                // t.Run("sub", ...) groups that hold the cursor
                let cx = Cx::new(Lang::Go, text, off, &self.limits);
                let a = cx.tok_at(it.start);
                let b = cx.tok_at(it.end).min(cx.toks.len());
                let mut subs: Vec<String> = Vec::new();
                for k in a..b {
                    if cx.toks[k].kind == T::Ident && cx.text(k) == "Run" && k >= 1 && cx.is_punct(k - 1, b'.') && cx.is_punct(k + 1, b'(') && k + 2 < b && cx.toks[k + 2].kind == T::Str {
                        // the matching close of the call
                        let mut depth = 0i32;
                        let mut close = None;
                        for (j, tj) in cx.toks.iter().enumerate().take(b).skip(k + 1) {
                            if tj.kind == T::Punct {
                                match tj.ch {
                                    b'(' | b'[' | b'{' => depth += 1,
                                    b')' | b']' | b'}' => {
                                        depth -= 1;
                                        if depth == 0 {
                                            close = Some(j);
                                            break;
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                        let end = close.map(|j| cx.toks[j].end as usize).unwrap_or(it.end as usize);
                        if cx.toks[k].start as usize <= off && off <= end {
                            let raw = cx.text(k + 2);
                            let inner = raw.trim_matches('"').trim_matches('`');
                            subs.push(inner.replace(' ', "_"));
                        }
                    }
                }
                for sub in subs {
                    name.push('/');
                    name.push_str(&sub);
                }
            }
        }
        Some(TestTarget { package: Some(package), target: CargoTarget::Any, path: Vec::new(), name, exact: true })
    }
}

#[cfg(test)]
#[path = "project_test.rs"]
mod tests;
