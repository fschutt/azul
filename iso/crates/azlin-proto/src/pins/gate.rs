//! The one way a source gate reads the code (ARCH27 RF12; the coordinator's gate rules, 2026-11-01).
//! Every lane's gate had the same holes: it cut a file at its first `#[cfg(test)]` as text, read a
//! partial list of needles with no case of its own per needle, and skipped silently what it could
//! not read. Here:
//!
//! - [`files`] reads every file a build compiles under the roots a gate names, each root with the
//!   least number of files it must hold. A crate's files are its module tree from its targets
//!   (`lib.rs`, `main.rs`, `bin/`); a file only a test build compiles is a test file. A `.rs` file
//!   under a root that no build compiles, a file that cannot be read and a root that holds too few
//!   files fail the gate.
//! - [`code`] (from [`super::source`]) blanks the test items and the comments with the lexer, not
//!   by text: what follows a test module in the middle of a file is read, a brace in a string is
//!   none, and every line number is the file's.
//! - A [`Needle`] is data: what it finds, and its own cases - lines it must find and lines it must
//!   not. [`self_test`] runs every case through [`code`] (in a function's body: found; in a test
//!   module or a comment: not found) and fails on a needle without cases.
//! - [`judge`] takes the hits and the [`Allow`]ances, each with why: a hit no allowance takes, an
//!   allowance whose count is not the code's and an allowance nothing uses fail.
//!
//! [`Gate::run`] does all of it in that order.
//!
//! [`kit`] is the second way to judge (ARCH29 C3a), beside the allowances: the exception is a
//! comment at the hit, the debt a generated baseline that only falls, and the ratchet is git.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub use super::source::code;
use super::source::module_files;

pub mod kit;

/// The repository's root (azlin-proto is `iso/crates/azlin-proto`).
pub fn repo() -> PathBuf {
    let r = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    std::fs::canonicalize(&r).unwrap_or_else(|e| panic!("{}: {e}", r.display()))
}

/// A tree a gate reads: a crate's `src` (`iso/crates/azinit/src`), or a directory of crates
/// (`iso/crates`: each `*/src`), from the repository's root; and the least number of compiled
/// files it holds (a scan that finds fewer read the wrong place).
#[derive(Debug, Clone, Copy)]
pub struct Root {
    pub dir: &'static str,
    pub min_files: usize,
}

/// One compiled file as a gate reads it.
#[derive(Debug, Clone)]
pub struct Code {
    /// From the repository's root, `/`-separated.
    pub rel: String,
    pub path: PathBuf,
    /// The file as it is.
    pub source: String,
    /// [`code`] of it: test items and comments blanked, line breaks kept.
    pub text: String,
}

impl Code {
    /// Its lines of code, from 1.
    pub fn lines(&self) -> impl Iterator<Item = (usize, &str)> {
        self.text.lines().enumerate().map(|(i, l)| (i + 1, l))
    }

    /// Line `n` (from 1) of the source, trimmed: what a finding quotes.
    pub fn source_line(&self, n: usize) -> &str {
        self.source
            .lines()
            .nth(n.wrapping_sub(1))
            .unwrap_or("")
            .trim()
    }
}

fn canonical(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// What a root holds: each crate as (the directory whose `.rs` files must all be compiled, the
/// targets its module trees start from). A root is a crate's `src`, one package (its
/// `Cargo.toml` beside `src/`), or a directory of packages.
fn crates_of(dir: &Path) -> Vec<(PathBuf, Vec<PathBuf>)> {
    let is_src = |d: &Path| d.join("lib.rs").is_file() || d.join("main.rs").is_file();
    let is_package = |p: &Path| p.join("Cargo.toml").is_file() && is_src(&p.join("src"));
    if is_src(dir) {
        return vec![(dir.to_path_buf(), targets(dir))];
    }
    let mut packages: Vec<PathBuf> = if is_package(dir) {
        vec![dir.to_path_buf()]
    } else {
        let rd = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
        rd.map(|e| {
            e.unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
                .path()
        })
        .filter(|p| is_package(p))
        .collect()
    };
    packages.sort();
    assert!(
        !packages.is_empty(),
        "{}: no crate (Cargo.toml, src/lib.rs or src/main.rs) under it",
        dir.display()
    );
    packages
        .into_iter()
        .map(|p| {
            let mut t = targets(&p.join("src"));
            if p.join("build.rs").is_file() {
                t.push(p.join("build.rs"));
            }
            let ex = p.join("examples");
            if ex.is_dir() {
                t.extend(entry_files(&ex));
            }
            (p, t)
        })
        .collect()
}

/// `dir`'s `*.rs` and `*/main.rs` (a target directory's entry files).
fn entry_files(dir: &Path) -> Vec<PathBuf> {
    let rd = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    let mut out = Vec::new();
    for e in rd {
        let p = e
            .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
            .path();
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
    let bin = src.join("bin");
    if bin.is_dir() {
        out.extend(entry_files(&bin));
    }
    out
}

/// Every `.rs` file under `dir`, but in a crate's test and bench targets (`tests/`, `benches/`
/// beside a `Cargo.toml`) and in `target/`; a directory that cannot be read fails.
fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let rd = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
    let package = dir.join("Cargo.toml").is_file();
    for e in rd {
        let p = e
            .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
            .path();
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        if p.is_dir() {
            let test_target = package && (name == "tests" || name == "benches");
            if !test_target && name != "target" {
                rs_files(&p, out);
            }
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// Every file a build compiles under `roots` (outside tests), read, as [`Code`]. Fails on a file
/// it cannot read, a `.rs` file under a root that no build compiles (not even a test build), and a
/// root with fewer than its `min_files`.
pub fn files(roots: &[Root]) -> Vec<Code> {
    let repo = repo();
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for root in roots {
        let dir = canonical(&repo.join(root.dir));
        let mut n = 0;
        for (src, crate_targets) in crates_of(&dir) {
            let (mut shipped, mut built) = (BTreeSet::new(), BTreeSet::new());
            for t in crate_targets {
                shipped.extend(module_files(&t, false).iter().map(|p| canonical(p)));
                built.extend(module_files(&t, true).iter().map(|p| canonical(p)));
            }
            let mut listed = Vec::new();
            rs_files(&src, &mut listed);
            let orphans: Vec<String> = listed
                .iter()
                .map(|p| canonical(p))
                .filter(|p| !built.contains(p))
                .map(|p| p.display().to_string())
                .collect();
            assert!(
                orphans.is_empty(),
                "{}: files no build compiles, so no gate can vouch for them (declare or delete them): {orphans:#?}",
                src.display()
            );
            for path in shipped {
                if !path.starts_with(&dir) {
                    continue;
                }
                n += 1;
                if !seen.insert(path.clone()) {
                    continue;
                }
                let source = std::fs::read_to_string(&path)
                    .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                let rel = path
                    .strip_prefix(&repo)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                let text = code(&source);
                out.push(Code {
                    rel,
                    path,
                    source,
                    text,
                });
            }
        }
        assert!(
            n >= root.min_files,
            "{}: {n} compiled files, fewer than the {} the gate counts on",
            root.dir,
            root.min_files
        );
    }
    out
}

/// What a needle finds in one file's code: the line (from 1) of each occurrence.
type Finder = Box<dyn Fn(&str) -> Vec<usize>>;

/// A rule's mark in the code, with its own cases: lines it must find and lines it must not.
pub struct Needle {
    pub name: String,
    find: Finder,
    pub planted: Vec<String>,
    pub clean: Vec<String>,
}

fn owned(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

impl Needle {
    /// A needle that is this text on one line (each occurrence counts).
    pub fn text(pat: &str, planted: &[&str], clean: &[&str]) -> Needle {
        let p = pat.to_string();
        Needle::line(pat, move |l| l.matches(p.as_str()).count(), planted, clean)
    }

    /// A needle found line by line: `count(line)` occurrences on a line of code.
    pub fn line(
        name: &str,
        count: impl Fn(&str) -> usize + 'static,
        planted: &[&str],
        clean: &[&str],
    ) -> Needle {
        Needle {
            name: name.to_string(),
            find: Box::new(move |code: &str| {
                code.lines()
                    .enumerate()
                    .flat_map(|(i, l)| std::iter::repeat_n(i + 1, count(l)))
                    .collect()
            }),
            planted: owned(planted),
            clean: owned(clean),
        }
    }

    /// A needle read over a whole file's code (it may span lines, or need its structure):
    /// `find(code)` gives the line of each occurrence.
    pub fn spanning(
        name: &str,
        find: impl Fn(&str) -> Vec<usize> + 'static,
        planted: &[String],
        clean: &[String],
    ) -> Needle {
        Needle {
            name: name.to_string(),
            find: Box::new(find),
            planted: planted.to_vec(),
            clean: clean.to_vec(),
        }
    }

    /// The lines of `code` (a file's [`code`]) where it is, once per occurrence.
    pub fn find(&self, code: &str) -> Vec<usize> {
        (self.find)(code)
    }
}

/// Each needle's own cases, run through [`code`] as a file would be: every planted case is found
/// in a function's body and found neither in a test module nor in a comment; no clean case is
/// found. A needle without a planted or a clean case fails.
pub fn self_test(needles: &[Needle]) {
    let mut wrong = Vec::new();
    assert!(!needles.is_empty(), "a gate without needles");
    for n in needles {
        if n.planted.is_empty() || n.clean.is_empty() {
            wrong.push(format!(
                "{}: a needle needs a planted and a clean case",
                n.name
            ));
        }
        for p in &n.planted {
            let body = format!("fn planted() {{\n{p}\n}}\n");
            if n.find(&code(&body)).is_empty() {
                wrong.push(format!("{}: misses its planted case {p:?}", n.name));
            }
            let tests = format!("#[cfg(test)]\nmod tests {{\n    fn planted() {{\n{p}\n    }}\n}}\nfn after() {{}}\n");
            if !n.find(&code(&tests)).is_empty() {
                wrong.push(format!("{}: finds {p:?} in a test module", n.name));
            }
            let commented: String = p.lines().map(|l| format!("// {l}\n")).collect();
            if !n.find(&code(&commented)).is_empty() {
                wrong.push(format!("{}: finds {p:?} in a comment", n.name));
            }
        }
        for c in &n.clean {
            let body = format!("fn clean() {{\n{c}\n}}\n");
            if !n.find(&code(&body)).is_empty() {
                wrong.push(format!("{}: finds its clean case {c:?}", n.name));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "the gate's needles fail their own cases:\n{}",
        wrong.join("\n")
    );
}

/// One occurrence of a needle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub rel: String,
    pub line: usize,
    pub needle: String,
    /// The source's line, trimmed.
    pub text: String,
}

/// Every occurrence of every needle in `files`.
pub fn hits(files: &[Code], needles: &[Needle]) -> Vec<Hit> {
    let mut out = Vec::new();
    for f in files {
        for n in needles {
            for line in n.find(&f.text) {
                out.push(Hit {
                    rel: f.rel.clone(),
                    line,
                    needle: n.name.clone(),
                    text: f.source_line(line).to_string(),
                });
            }
        }
    }
    out
}

/// Where a needle may occur, and why.
#[derive(Debug, Clone, Copy)]
pub struct Allow {
    /// A file from the repository's root, or a directory ending in `/`.
    pub file: &'static str,
    /// One needle by its name; `None`: every needle.
    pub needle: Option<&'static str>,
    /// Exactly this many occurrences; `None`: any number, at least one.
    pub count: Option<usize>,
    pub why: &'static str,
}

impl Allow {
    /// Every needle in `file` (or under a directory ending in `/`), at least once.
    pub const fn file(file: &'static str, why: &'static str) -> Allow {
        Allow {
            file,
            needle: None,
            count: None,
            why,
        }
    }

    /// `needle` in `file`, at least once.
    pub const fn needle(file: &'static str, needle: &'static str, why: &'static str) -> Allow {
        Allow {
            file,
            needle: Some(needle),
            count: None,
            why,
        }
    }

    /// `needle` in `file` exactly `count` times: one more is a new site, one fewer a stale count.
    pub const fn exactly(
        file: &'static str,
        needle: &'static str,
        count: usize,
        why: &'static str,
    ) -> Allow {
        Allow {
            file,
            needle: Some(needle),
            count: Some(count),
            why,
        }
    }

    fn takes(&self, h: &Hit) -> bool {
        let in_file = match self.file.strip_suffix('/') {
            Some(dir) => h.rel.starts_with(&format!("{dir}/")),
            None => h.rel == self.file,
        };
        in_file && self.needle.is_none_or(|n| n == h.needle)
    }
}

/// What `allows` leave of `hits` (each hit no allowance takes, in the order of `hits`), and what is
/// wrong with the allowances themselves: each whose count is not the number of hits it takes and
/// each that takes none. [`judge`] and the gate kit's judgement are built on it.
fn apply<'a>(
    hits: impl IntoIterator<Item = &'a Hit>,
    allows: &[Allow],
) -> (Vec<&'a Hit>, Vec<String>) {
    let mut left = Vec::new();
    let mut taken = vec![0usize; allows.len()];
    for h in hits {
        match allows.iter().position(|a| a.takes(h)) {
            Some(i) => taken[i] += 1,
            None => left.push(h),
        }
    }
    let mut wrong = Vec::new();
    for (a, n) in allows.iter().zip(&taken) {
        match a.count {
            Some(c) if c != *n => wrong.push(format!(
                "{} holds {n} x {} where its allowance says {c} ({})",
                a.file,
                a.needle.unwrap_or("any needle"),
                a.why
            )),
            None if *n == 0 => wrong.push(format!(
                "{}: an allowance nothing uses any more ({}; {})",
                a.file,
                a.needle.unwrap_or("any needle"),
                a.why
            )),
            _ => {}
        }
    }
    (left, wrong)
}

/// What is wrong with `hits` under `allows`: each hit no allowance takes, each allowance whose
/// count is not the number of hits it takes, each allowance that takes none. Empty: the gate holds.
pub fn judge(hits: &[Hit], allows: &[Allow]) -> Vec<String> {
    let (left, allowance) = apply(hits, allows);
    let mut wrong: Vec<String> = left
        .iter()
        .map(|h| format!("{}:{}: {} ({})", h.rel, h.line, h.text, h.needle))
        .collect();
    wrong.extend(allowance);
    wrong
}

/// A gate: where it reads, what it looks for, and where that may stand.
pub struct Gate<'a> {
    pub name: &'a str,
    pub roots: &'a [Root],
    pub needles: Vec<Needle>,
    pub allows: &'a [Allow],
}

impl Gate<'_> {
    /// The needles' own cases ([`self_test`]), then the files ([`files`]), their hits and the
    /// judgement ([`judge`]); fails with every finding. The hits, for a gate's own further checks.
    pub fn run(&self) -> Vec<Hit> {
        self_test(&self.needles);
        let files = files(self.roots);
        let found = hits(&files, &self.needles);
        let wrong = judge(&found, self.allows);
        assert!(
            wrong.is_empty(),
            "{}: {} finding(s):\n{}",
            self.name,
            wrong.len(),
            wrong.join("\n")
        );
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(rel: &str, needle: &str) -> Hit {
        Hit {
            rel: rel.into(),
            line: 1,
            needle: needle.into(),
            text: String::new(),
        }
    }

    #[test]
    fn a_needle_finds_its_planted_case_and_not_its_clean_one_nor_in_tests_or_comments() {
        let n = Needle::text(
            "fs::rename(",
            &["std::fs::rename(a, b)?;"],
            &["rename_synced(a, b)?;"],
        );
        self_test(&[n]);
        let src = "fn a() {\n    std::fs::rename(a, b)?; std::fs::rename(c, d)?;\n}\n#[cfg(test)]\nmod t {\n    fn b() { std::fs::rename(a, b); let _ = \"}\"; }\n}\n// std::fs::rename(x)\nfn c() {\n    std::fs::rename(e, f)?;\n}\n";
        let n = Needle::text("fs::rename(", &["fs::rename(a, b)"], &["x"]);
        assert_eq!(
            n.find(&code(src)),
            vec![2, 2, 10],
            "after the test module too, not in it"
        );
    }

    #[test]
    #[should_panic(expected = "a needle needs a planted and a clean case")]
    fn a_needle_without_its_cases_fails() {
        self_test(&[Needle::text("x(", &["x(1)"], &[])]);
    }

    #[test]
    #[should_panic(expected = "misses its planted case")]
    fn a_needle_that_misses_its_planted_case_fails() {
        self_test(&[Needle::text("x(", &["y(1)"], &["z"])]);
    }

    #[test]
    #[should_panic(expected = "finds its clean case")]
    fn a_needle_that_finds_its_clean_case_fails() {
        self_test(&[Needle::text("x(", &["x(1)"], &["x(2)"])]);
    }

    #[test]
    fn allowances_take_their_hits_count_them_and_go_stale() {
        let hits = vec![
            hit("a/durable.rs", "w"),
            hit("a/sink.rs", "w"),
            hit("a/sink.rs", "w"),
            hit("a/other.rs", "w"),
            hit("a/testing/x.rs", "v"),
        ];
        let allows = [
            Allow::file("a/durable.rs", "the helper"),
            Allow::exactly("a/sink.rs", "w", 2, "two sinks"),
            Allow::file("a/testing/", "the harness"),
        ];
        assert_eq!(
            judge(&hits, &allows),
            vec!["a/other.rs:1:  (w)".to_string()]
        );
        let fewer = [Allow::exactly("a/sink.rs", "w", 3, "three")];
        assert!(judge(&hits[1..3], &fewer)[0].contains("holds 2 x w where its allowance says 3"));
        let stale = [Allow::file("a/gone.rs", "gone")];
        assert!(judge(&[], &stale)[0].contains("nothing uses"));
    }

    #[test]
    fn the_files_of_a_crate_are_its_compiled_modules_and_not_its_test_files() {
        let files = files(&[Root {
            dir: "iso/crates/azlin-proto/src",
            min_files: 50,
        }]);
        let rels: Vec<&str> = files.iter().map(|f| f.rel.as_str()).collect();
        assert!(
            rels.contains(&"iso/crates/azlin-proto/src/lib.rs"),
            "{rels:?}"
        );
        assert!(rels.contains(&"iso/crates/azlin-proto/src/pins/gate.rs"));
        assert!(
            !rels.iter().any(|r| r.ends_with("_tests.rs")),
            "a test file is no compiled module: {rels:?}"
        );
        // this module's tests are blanked
        let me = files
            .iter()
            .find(|f| f.rel.ends_with("pins/gate.rs"))
            .unwrap();
        assert!(!me.text.contains("fn a_needle_without_its_cases_fails"));
        assert_eq!(me.text.lines().count(), me.source.lines().count());
    }

    /// A package's directory is a root too (the secret gate lists each crate): its src's files
    /// and its examples, the same files a directory of crates reads for it.
    #[test]
    fn a_package_directory_is_one_crate_with_its_examples() {
        let rels = |dir: &'static str| -> BTreeSet<String> {
            files(&[Root { dir, min_files: 1 }])
                .into_iter()
                .map(|f| f.rel)
                .collect()
        };
        let package = rels("iso/crates/azlin-client");
        let src = rels("iso/crates/azlin-client/src");
        assert!(package.is_superset(&src) && !src.is_empty());
        assert!(
            package
                .iter()
                .any(|r| r.starts_with("iso/crates/azlin-client/examples/")),
            "{package:?}"
        );
        let all = rels("iso/crates");
        assert!(all.is_superset(&package));
    }

    #[test]
    #[should_panic(expected = "fewer than the")]
    fn a_root_with_too_few_files_fails() {
        files(&[Root {
            dir: "iso/crates/azlin-proto/src",
            min_files: 100_000,
        }]);
    }
}
