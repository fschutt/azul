//! Gate: what nobody turns on, starts or reports is found on the day it is left behind.
//!
//! Three things stay in a tree for months without an error, and a reader takes them for code that runs:
//!
//! - **a feature** that no build turns on. The code behind it is compiled by nobody. Example: `gnome-menus` was dropped from
//!   the default features, and the windows of GNOME had no menu bar until a person looked.
//! - **a program in `scripts/` or `experiments/`** that no other file names: no workflow, no page of the guide, no other
//!   script. In December 2026 that were 236 of 781.
//! - **`#[allow(dead_code)]`** without a word why. The compiler had found code that nobody calls, and was told to be quiet.
//!
//! Three registers beside this file hold what is there today. The numbers only fall, as in `env_members_gate.rs`. After a
//! place is gone, this writes the lower numbers down:
//!
//! ```text
//! cargo test -p azlin-srcgate --test left_behind_gate -- --ignored
//! ```

use std::collections::{BTreeMap, BTreeSet};

use azul_srcgate::{
    files, hits,
    manifest::{turned_on, Manifest},
    packages, self_test, tree, workspace, Hit, Kept, Located, Orphans, Rule, ENGINE, PROGRAMS,
};

static REGISTERS: &[Kept] = &[
    Kept {
        file: "libs/srcgate/tests/left_features.txt",
        places: features,
        instead: "Turn the feature on where it is needed (the default features, a package that uses this one, or `--features` in a job), or take it \
                  out together with the code behind it. A feature for people who use the crate from outside gets a line with the reason.",
    },
    Kept {
        file: "libs/srcgate/tests/left_scripts.txt",
        places: scripts,
        instead: "Name the program where it is started or explained (a workflow, own_gates.txt, a guide, another script), or take it out: git keeps it.",
    },
    Kept {
        file: "libs/srcgate/tests/dead_code.txt",
        places: dead_code,
        instead: "Take the code out. Code that only some systems use gets a `#[cfg(..)]`. What has to stay says why: \
                  `#[expect(dead_code, reason = \"read by the debugger\")]`.",
    },
];

/// A job that starts every program of a folder whose name fits.
struct Pattern {
    /// The file that starts them, and the words in it. When the words are gone, the pattern no longer counts and the test says so.
    by: &'static str,
    words: &'static str,
    folder: &'static str,
    start: &'static str,
    end: &'static str,
}

static PATTERNS: &[Pattern] = &[
    Pattern { by: ".github/workflows/rust.yml", words: "for t in scripts/ci/test_*.py; do", folder: "scripts/ci", start: "test_", end: ".py" },
    Pattern { by: ".github/workflows/rust.yml", words: "node --test test/*.test.mjs", folder: "scripts/workers/test", start: "", end: ".test.mjs" },
];

/// Endings of programs. A file without an ending is one when it starts with `#!`.
static PROGRAM: &[&str] = &["bat", "cmd", "js", "mjs", "pl", "ps1", "py", "rb", "sh", "swift"];

/// Endings of files that can start a program or a build.
static STARTS: &[&str] = &["bat", "cmd", "js", "mjs", "ps1", "py", "sh", "toml", "txt", "yaml", "yml"];

/// Larger files are data: a recorded page, a table of glyphs.
const LARGEST: u64 = 512 * 1024;

fn ending(file: &str) -> &str {
    let name = file.rsplit('/').next().unwrap_or(file);
    name.rsplit_once('.').map_or("", |(_, ending)| ending)
}

/// Whether the file is a list that a gate reads. A line in `left_scripts.txt` does not start the script, and one in
/// `scripts/ci/features.txt` says what a feature is and turns nothing on.
fn is_register(file: &str) -> bool {
    file == "scripts/ci/features.txt" || (file.starts_with("libs/srcgate/tests/") && file.ends_with(".txt"))
}

/// Every text of the tree, from the root of the workspace, without the registers of the gates.
fn texts() -> Vec<(String, String)> {
    let base = workspace();
    let all = tree(&base).unwrap_or_else(|wrong| panic!("{wrong}"));
    let small = |file: &str| std::fs::metadata(base.join(file)).is_ok_and(|about| about.len() <= LARGEST);
    all.into_iter()
        .filter(|file| !is_register(file) && small(file))
        .filter_map(|file| {
            // a picture is no text
            let text = String::from_utf8(std::fs::read(base.join(&file)).ok()?).ok()?;
            Some((file, text))
        })
        .collect()
}

/// The names in a line: `python3 scripts/ci/own_ci.py --only=a` has `python3`, `scripts`, `ci`, `own_ci.py`, `--only` and `a`.
fn names(line: &str) -> impl Iterator<Item = &str> {
    line.split(|c: char| !(c.is_alphanumeric() || "_-.@".contains(c))).map(|name| name.trim_end_matches('.')).filter(|name| !name.is_empty())
}

/// Whether a line of a job or a script turns a feature on: `--features mail-gate`, `CARGO_FEATURES="a b"`. A feature with one plain
/// word for a name (`pdf`) counts only on a line that speaks of features.
fn names_feature(line: &str, feature: &str) -> bool {
    let plain = !feature.contains(['-', '_']);
    (!plain || line.to_ascii_lowercase().contains("feature")) && names(line).any(|name| name == feature)
}

/// The features that no build of the workspace turns on.
fn features() -> Vec<Hit> {
    let base = workspace();
    let read = |package: &String| {
        let file = format!("{package}/Cargo.toml");
        let text = std::fs::read_to_string(base.join(&file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        (file, Manifest::parse(&text), text)
    };
    let all: Vec<(String, Manifest, String)> = packages(&base).unwrap_or_else(|wrong| panic!("{wrong}")).iter().map(read).collect();
    let manifests: Vec<Manifest> = all.iter().map(|(_, manifest, _)| manifest.clone()).collect();
    let wanted: BTreeSet<&str> = manifests.iter().flat_map(|manifest| manifest.features.keys().map(String::as_str)).collect();
    let mut named = BTreeSet::new();
    for (_, text) in texts().iter().filter(|(file, _)| STARTS.contains(&ending(file)) && !file.ends_with("Cargo.toml")) {
        for line in text.lines() {
            named.extend(names(line).filter_map(|name| wanted.get(name).copied()).filter(|feature| names_feature(line, feature)));
        }
    }
    let on = turned_on(&manifests, |feature| named.contains(feature));
    let mut found = Vec::new();
    for (file, manifest, text) in &all {
        for feature in manifest.features.keys().filter(|feature| !on.contains(&(manifest.package.clone(), (*feature).clone()))) {
            let starts = |line: &str| line.trim_start().trim_start_matches('"').strip_prefix(feature.as_str()).is_some_and(|rest| rest.starts_with([' ', '=', '"']));
            let line = text.lines().position(starts).map_or(1, |at| at + 1);
            found.push(Hit { rel: format!("{file}#{feature}"), line, rule: "feature".into(), text: text.lines().nth(line - 1).unwrap_or("").trim().into() });
        }
    }
    found
}

/// The programs of `texts` in `scripts/` and in the folders `experiments/` that no other file names.
fn unnamed(texts: &[(String, String)], patterns: &[Pattern]) -> Vec<Hit> {
    let ours = |file: &str| file.starts_with("scripts/") || file.split('/').any(|folder| folder == "experiments");
    let program = |file: &str, text: &str| PROGRAM.contains(&ending(file)) || (ending(file).is_empty() && text.starts_with("#!"));
    let started = |file: &str| {
        let (folder, name) = file.rsplit_once('/').unwrap_or(("", file));
        patterns.iter().any(|one| one.folder == folder && name.starts_with(one.start) && name.ends_with(one.end))
    };
    let mut left: BTreeSet<&str> = texts.iter().filter(|(file, text)| ours(file) && program(file, text) && !started(file)).map(|(file, _)| file.as_str()).collect();
    // by the name of the file, and by the name that an `import` of Python or JavaScript uses
    let mut by_name: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for file in left.iter().copied() {
        let name = file.rsplit('/').next().unwrap_or(file);
        by_name.entry(name).or_default().push(file);
        if let Some(module) = name.strip_suffix(".py") {
            by_name.entry(module).or_default().push(file);
        }
    }
    for (file, text) in texts {
        for line in text.lines() {
            let import = STARTS.contains(&ending(file)) && ["import ", "from ", " -m "].iter().any(|word| line.contains(word));
            for name in names(line) {
                for program in by_name.get(name).into_iter().flatten().filter(|program| **program != file) {
                    if import || program.ends_with(name) {
                        left.remove(program);
                    }
                }
            }
        }
    }
    let hit = |file: &str| Hit { rel: file.to_string(), line: 1, rule: "script".into(), text: "no other file names it".into() };
    left.into_iter().map(hit).collect()
}

fn scripts() -> Vec<Hit> {
    unnamed(&texts(), PATTERNS)
}

/// `allow(dead_code)` and `allow(unused)` without `reason = ".."`.
fn without_reason(t: &[Located]) -> Vec<usize> {
    let mut found = Vec::new();
    for (at, word) in t.iter().enumerate() {
        if !word.tok.is_ident("allow") || !t.get(at + 1).is_some_and(|next| next.tok.is_punct('(')) {
            continue;
        }
        let end = t[at..].iter().position(|one| one.tok.is_punct(')')).map_or(t.len(), |length| at + length);
        let has = |name: &str| t[at..end].iter().any(|one| one.tok.is_ident(name));
        if (has("dead_code") || has("unused")) && !has("reason") {
            found.push(word.line);
        }
    }
    found
}

fn dead_code() -> Vec<Hit> {
    let rules = [Rule::new(
        "dead-code",
        without_reason,
        &[
            "#[allow(dead_code)]\nfn old() {}",
            "#[allow(clippy::all, dead_code)]\nfn old() {}",
            "#[cfg_attr(windows, allow(unused))]\nfn old() {}",
        ],
        &[
            "#[allow(dead_code, reason = \"the debugger (gdb) reads it\")]\nfn old() {}",
            "#[expect(dead_code, reason = \"the next step uses it\")]\nfn old() {}",
            "#[allow(unused_mut)]\nlet mut a = 1;",
        ],
    )];
    self_test(&rules);
    let mut found = Vec::new();
    for roots in [ENGINE, PROGRAMS] {
        let read = files(&workspace(), roots, Orphans::Ignore).unwrap_or_else(|wrong| panic!("{}", wrong.join("\n")));
        found.extend(hits(&read, &rules));
    }
    found
}

#[test]
fn nothing_new_is_left_behind() {
    let wrong: Vec<String> = REGISTERS.iter().filter_map(|kept| kept.check().err()).collect();
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n\n"));
}

#[test]
fn the_jobs_still_start_the_programs_that_fit_a_pattern() {
    for one in PATTERNS {
        let text = std::fs::read_to_string(workspace().join(one.by)).unwrap_or_else(|e| panic!("{}: {e}", one.by));
        assert!(text.contains(one.words), "{} does not hold `{}` any more; who starts {}/{}*{} now?", one.by, one.words, one.folder, one.start, one.end);
    }
}

#[test]
fn a_program_is_named_by_its_file_or_by_an_import_and_not_by_itself() {
    let text = |file: &str, text: &str| (file.to_string(), text.to_string());
    let texts = [
        text("scripts/started.sh", "# started.sh"),
        text("scripts/alone.sh", "# usage: alone.sh FOLDER"),
        text("scripts/shared.py", ""),
        text("scripts/common.py", ""),
        text("scripts/ci/test_all.py", ""),
        text("scripts/notes.md", "alone.sh.bak, and what they have in common"),
        text("scripts/tool", "#!/bin/sh"),
        text("scripts/LICENSE", "MIT"),
        text("libs/a/experiments/try.mjs", "import { x } from './shared.py'"),
        text("libs/a/src/run.sh", ""),
        text(".github/workflows/a.yml", "run: bash scripts/started.sh && python3 -m shared"),
    ];
    let left: Vec<String> = unnamed(&texts, PATTERNS).into_iter().map(|hit| hit.rel).collect();
    assert_eq!(left, ["libs/a/experiments/try.mjs", "scripts/alone.sh", "scripts/common.py", "scripts/tool"]);
}

#[test]
fn a_feature_with_a_plain_name_counts_only_where_features_are_named() {
    assert!(names_feature("cargo test -p a --features pdf,mail-gate", "pdf"));
    assert!(names_feature("  FEATURES=\"mail-gate x\"", "mail-gate"));
    assert!(names_feature("bash build.sh mail-gate", "mail-gate"));
    assert!(!names_feature("cp a.pdf out/pdf", "pdf"));
    assert!(!names_feature("--features mail-gate-2", "mail-gate"));
}

#[test]
#[cfg_attr(not(feature = "tests-by-hand"), ignore = "it changes the three registers; start it by hand after something is gone")]
fn write_the_lower_numbers() {
    REGISTERS.iter().for_each(Kept::write_the_lower_numbers);
}
