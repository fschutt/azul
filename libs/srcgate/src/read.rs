//! The files a gate reads: every file a build compiles under the roots it names, each as the
//! source and as [`crate::code`].
//!
//! A root is a crate's `src` directory (`libs/storage/src`), one package (its
//! `Cargo.toml` beside `src/`), or a directory of packages (`examples`: each package in it). A
//! package's files are the module trees of its targets (`lib.rs`, `main.rs`, `bin/*.rs`,
//! `bin/*/main.rs`, `build.rs`, `examples/*.rs`, and the `path` of a `[lib]` or a `[[bin]]` of its
//! `Cargo.toml` that stands elsewhere: `src/tray_main.rs`). In a package with a `build.rs` the files
//! outside of the folders of cargo are read too, for example `programs/child.rs`, which the build
//! script gives to a compiler. A file only a test build compiles is a test file and is not read. A root that holds too few files was read in the wrong place and
//! fails.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use crate::{find, lex, tree::module_files};

/// A tree a gate reads, from the base directory the gate runs against (the workspace's root),
/// and the least number of compiled files it holds (a scan that finds fewer read the wrong
/// place).
#[derive(Debug, Clone, Copy)]
pub struct Root {
    pub dir: &'static str,
    pub min_files: usize,
}

/// One compiled file as a gate reads it.
#[derive(Debug, Clone)]
pub struct Code {
    /// From the base directory, `/`-separated.
    pub rel: String,
    pub path: PathBuf,
    /// The file as it is.
    pub source: String,
    /// [`lex::code`] of it: test items and comments blanked, line breaks kept.
    pub text: String,
}

impl Code {
    /// The tokens of the code with their lines.
    #[must_use]
    pub fn tokens(&self) -> Vec<find::Located> {
        find::locate(&self.text)
    }

    /// Line `n` (from 1) of the source, trimmed: what a finding quotes.
    #[must_use]
    pub fn source_line(&self, n: usize) -> &str {
        self.source
            .lines()
            .nth(n.wrapping_sub(1))
            .unwrap_or("")
            .trim()
    }
}

/// How a gate takes the files no build compiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orphans {
    /// A `.rs` file under a root that no build compiles (not even a test build) fails the gate:
    /// no gate can vouch for code that is not in the module tree.
    Fail,
    /// They are left alone (a root that holds generated or vendored trees).
    Ignore,
}

fn canonical(p: &Path) -> Result<PathBuf, String> {
    std::fs::canonicalize(p).map_err(|e| format!("{}: {e}", p.display()))
}

/// `dir`'s `*.rs` and `*/main.rs` (a target directory's entry files).
fn entry_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for p in rd.flatten().map(|e| e.path()) {
        if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        } else if p.join("main.rs").is_file() {
            out.push(p.join("main.rs"));
        }
    }
    out.sort();
    out
}

/// A crate's targets in `src`: `lib.rs`, `main.rs`, `bin/*.rs`, `bin/*/main.rs`.
fn targets(src: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = ["lib.rs", "main.rs"]
        .iter()
        .map(|t| src.join(t))
        .filter(|p| p.is_file())
        .collect();
    out.extend(entry_files(&src.join("bin")));
    out
}

/// The `path = ".."` of the `[lib]` and the `[[bin]]` tables of a package's `Cargo.toml`, as files
/// below the package: the targets that do not stand where cargo looks for them
/// (`[[bin]] name = "azul-bridge-tray" path = "src/tray_main.rs"`). Read by lines - the manifests
/// of this workspace write a table's keys under its header - so a target the reading cannot
/// follow is left out and not guessed. (`[[test]]`, `[[bench]]` and `[[example]]` tables are not
/// shipped code.)
fn declared_targets(package: &Path) -> Vec<PathBuf> {
    let Ok(manifest) = std::fs::read_to_string(package.join("Cargo.toml")) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut in_target = false;
    for line in manifest.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.starts_with('[') {
            in_target = line == "[lib]" || line == "[[bin]]";
            continue;
        }
        if !in_target {
            continue;
        }
        let Some(value) = line
            .strip_prefix("path")
            .and_then(|rest| rest.trim_start().strip_prefix('='))
        else {
            continue;
        };
        let Some(quoted) = value.trim().strip_prefix('"') else {
            continue;
        };
        let Some(end) = quoted.find('"') else {
            continue;
        };
        let target = package.join(&quoted[..end]);
        if target.is_file() {
            out.push(target);
        }
    }
    out
}

/// The folders of a package that hold targets of cargo. What stands in them is found by its target.
static OF_CARGO: &[&str] = &["src", "tests", "benches", "examples"];

/// The `.rs` files of a package that stand in no folder of cargo. Only its build script can use them: it takes one in with
/// `include!("build_link.rs")`, or gives it to a compiler. A folder with a `Cargo.toml` is another package.
fn of_the_build_script(package: &Path) -> Result<Vec<PathBuf>, String> {
    let mut found = Vec::new();
    let mut folders = vec![package.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let wrong = |e: std::io::Error| format!("{}: {e}", folder.display());
        for entry in std::fs::read_dir(&folder).map_err(wrong)? {
            let entry = entry.map_err(wrong)?;
            let (path, name) = (entry.path(), entry.file_name().to_string_lossy().into_owned());
            if entry.file_type().map_err(wrong)?.is_dir() {
                let of_cargo = folder == package && OF_CARGO.contains(&name.as_str());
                let made = name == "target" || name == "node_modules" || path.join("CACHEDIR.TAG").is_file();
                if !of_cargo && !made && !name.starts_with('.') && !path.join("Cargo.toml").is_file() {
                    folders.push(path);
                }
            } else if path.extension().is_some_and(|x| x == "rs") {
                found.push(path);
            }
        }
    }
    found.sort();
    Ok(found)
}

/// What a root holds: each crate as (the directory whose `.rs` files must all be compiled, the
/// targets its module trees start from).
fn crates_of(dir: &Path) -> Result<Vec<(PathBuf, Vec<PathBuf>)>, String> {
    let is_src = |d: &Path| d.join("lib.rs").is_file() || d.join("main.rs").is_file();
    let is_package = |p: &Path| p.join("Cargo.toml").is_file() && is_src(&p.join("src"));
    // a package can have a `main.rs` of its own beside its `src`, as `dll` has
    if is_src(dir) && !is_package(dir) {
        // a `src` folder named as the root: the manifest beside it is read for its declared targets
        let mut t = targets(dir);
        for declared in dir.parent().map(declared_targets).unwrap_or_default() {
            if !t.contains(&declared) {
                t.push(declared);
            }
        }
        return Ok(vec![(dir.to_path_buf(), t)]);
    }
    let mut packages: Vec<PathBuf> = if is_package(dir) {
        vec![dir.to_path_buf()]
    } else {
        std::fs::read_dir(dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?
            .flatten()
            .map(|e| e.path())
            .filter(|p| is_package(p))
            .collect()
    };
    packages.sort();
    if packages.is_empty() {
        return Err(format!(
            "{}: no crate (Cargo.toml, src/lib.rs or src/main.rs) under it",
            dir.display()
        ));
    }
    packages
        .into_iter()
        .map(|p| -> Result<(PathBuf, Vec<PathBuf>), String> {
            let mut t = targets(&p.join("src"));
            if p.join("build.rs").is_file() {
                // the script itself is one of them
                t.extend(of_the_build_script(&p)?);
            }
            t.extend(entry_files(&p.join("examples")));
            for declared in declared_targets(&p) {
                if !t.contains(&declared) {
                    t.push(declared);
                }
            }
            Ok((p.join("src"), t))
        })
        .collect()
}

/// The programs and libraries of ours outside the engine, for a gate that goes through all of them.
pub static PROGRAMS: &[Root] = &[
    Root { dir: "apps", min_files: 500 },
    Root { dir: "doc/aztest", min_files: 1 },
    Root { dir: "iso/azworker", min_files: 2 },
    Root { dir: "iso/crates", min_files: 50 },
    Root { dir: "libs", min_files: 500 },
    Root { dir: "libs/azci-tools", min_files: 1 },
    Root { dir: "scripts/ci/ssh_phone_proof", min_files: 1 },
    Root { dir: "webrender/api", min_files: 8 },
    Root { dir: "webrender/build", min_files: 3 },
    Root { dir: "webrender/core", min_files: 40 },
    Root { dir: "webrender/glyph", min_files: 3 },
];

/// The engine and the program that makes its bindings and the site.
pub static ENGINE: &[Root] = &[
    Root { dir: "core/src", min_files: 20 },
    Root { dir: "css/src", min_files: 5 },
    Root { dir: "dll/src", min_files: 100 },
    Root { dir: "doc/src", min_files: 5 },
    Root { dir: "layout/src", min_files: 50 },
];

/// Every file below `base`, from `base` and in the order of the alphabet. Folders that a build makes (cargo marks them with a file
/// `CACHEDIR.TAG`), `node_modules` and hidden folders are left out, but `.github` is read. A link is not followed, it can lead out
/// of the tree.
///
/// # Errors
///
/// A folder that cannot be listed.
pub fn tree(base: &Path) -> Result<Vec<String>, String> {
    let mut found = Vec::new();
    let mut folders = vec![base.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let wrong = |e: std::io::Error| format!("{}: {e}", folder.display());
        for entry in std::fs::read_dir(&folder).map_err(wrong)? {
            let entry = entry.map_err(wrong)?;
            let (path, name) = (entry.path(), entry.file_name().to_string_lossy().into_owned());
            let kind = entry.file_type().map_err(wrong)?;
            if kind.is_dir() {
                let hidden = name.starts_with('.') && name != ".github";
                if !hidden && name != "node_modules" && name != "target" && !path.join("CACHEDIR.TAG").is_file() {
                    folders.push(path);
                }
            } else if kind.is_file() {
                found.push(path.strip_prefix(base).unwrap_or(&path).to_string_lossy().replace('\\', "/"));
            }
        }
    }
    found.sort();
    Ok(found)
}

/// The folder of every package below `base`, from `base`: `libs/dns`, `iso/crates/azctl`. A folder is one when its
/// `Cargo.toml` has a `[package]`. A gate for the whole tree compares this list with the files it read, so that a new
/// package is not left out in silence.
///
/// # Errors
///
/// A folder that cannot be listed.
pub fn packages(base: &Path) -> Result<Vec<String>, String> {
    let is_package = |manifest: &str| {
        std::fs::read_to_string(base.join(manifest)).is_ok_and(|text| text.lines().any(|line| line.trim() == "[package]"))
    };
    let mut found: Vec<String> = tree(base)?
        .iter()
        .filter_map(|file| file.strip_suffix("/Cargo.toml").filter(|_| is_package(file)))
        .map(str::to_string)
        .collect();
    found.sort();
    Ok(found)
}

/// Every `.rs` file under `dir` (a crate's `src`).
fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for p in rd.flatten().map(|e| e.path()) {
        if p.is_dir() {
            rs_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// Every file a build compiles under `roots` (outside tests), read, as [`Code`] - or what is
/// wrong: a root that cannot be read, a file that cannot be read, a `mod name;` without a file,
/// (with [`Orphans::Fail`]) a `.rs` file under a root that no build compiles, and a root with
/// fewer than its `min_files`.
///
/// # Errors
///
/// Every finding, as a sentence.
pub fn files(base: &Path, roots: &[Root], orphans: Orphans) -> Result<Vec<Code>, Vec<String>> {
    let mut wrong = Vec::new();
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    let base = canonical(base).map_err(|e| vec![e])?;
    for root in roots {
        let dir = match canonical(&base.join(root.dir)) {
            Ok(dir) => dir,
            Err(e) => {
                wrong.push(e);
                continue;
            }
        };
        let crates = match crates_of(&dir) {
            Ok(crates) => crates,
            Err(e) => {
                wrong.push(e);
                continue;
            }
        };
        let mut n = 0;
        for (src, crate_targets) in crates {
            let (mut shipped, mut built) = (BTreeSet::new(), BTreeSet::new());
            for t in crate_targets {
                let ship = module_files(&t, false);
                let test = module_files(&t, true);
                wrong.extend(ship.problems);
                wrong.extend(test.problems);
                shipped.extend(ship.files.iter().filter_map(|p| canonical(p).ok()));
                built.extend(test.files.iter().filter_map(|p| canonical(p).ok()));
            }
            if orphans == Orphans::Fail {
                let mut listed = Vec::new();
                rs_files(&src, &mut listed);
                let orphaned: Vec<String> = listed
                    .iter()
                    .filter_map(|p| canonical(p).ok())
                    .filter(|p| !built.contains(p))
                    .map(|p| p.display().to_string())
                    .collect();
                if !orphaned.is_empty() {
                    wrong.push(format!(
                        "{}: files no build compiles, so no gate can vouch for them (declare or \
                         delete them): {orphaned:#?}",
                        src.display()
                    ));
                }
            }
            for path in shipped {
                if !path.starts_with(&dir) {
                    continue;
                }
                n += 1;
                if !seen.insert(path.clone()) {
                    continue;
                }
                let source = match std::fs::read_to_string(&path) {
                    Ok(source) => source,
                    Err(e) => {
                        wrong.push(format!("{}: {e}", path.display()));
                        continue;
                    }
                };
                let rel = path
                    .strip_prefix(&base)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                let text = lex::code(&source);
                out.push(Code {
                    rel,
                    path,
                    source,
                    text,
                });
            }
        }
        if n < root.min_files {
            wrong.push(format!(
                "{}: {n} compiled files, fewer than the {} the gate counts on",
                root.dir, root.min_files
            ));
        }
    }
    if wrong.is_empty() {
        Ok(out)
    } else {
        Err(wrong)
    }
}
