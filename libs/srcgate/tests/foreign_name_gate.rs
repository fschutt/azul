//! Gate: a name that somebody else wrote does not become a path of azci by itself.
//!
//! A repository, an archive, a job and another machine bring the names of files. One of them can be a link, and a disk can take two of them for one (a Mac
//! does so with `AB` and `Ab`). After the link `AB -> ~/.ssh`, `fs::write(folder.join("Ab/config"), text)` writes into the home of the person. The
//! functions of `step_read`, `step_place` and `disk_names` in libs/azci go from folder to folder, follow no link, and ask the disk what stands at a name.
//!
//! This gate reads each file of azci that takes such names: the one that uses these functions, an archive or the lists of git, and each one that
//! `foreign_name_places.txt` beside this file names. That list has the number of plain calls which write to a path, and why they are right:
//!
//! ```text
//! 2 libs/azci/src/pack.rs | the archive that the person names
//! ```
//!
//! What counts: the functions of `std::fs` that make a file, a folder or a link or move one, and those of `azci::private` and `azci::fsio`, which write to a
//! path as well. Tests are not read. What the gate cannot see: a new file of azci that takes the names of others and uses none of the functions above.

use azul_srcgate::{files, hits, self_test, strings, workspace, Hit, Kept, Located, Orphans, Register, Root, Rule, Tok};

static PLACES: Kept = Kept {
    file: "libs/srcgate/tests/foreign_name_places.txt",
    places,
    instead: "Does the name come from a repository, an archive, a job, another machine or a server? Then read the file with `step_read::below` and put it into its \
              place with `disk_names::Fill`, or with a function of `step_place`. Is it a name of azci's own? Then write the new number and the reason into the list.",
};

static ROOTS: &[Root] = &[Root { dir: "libs/azci", min_files: 200 }];
/// The two files with the calls that are the safe way.
static HOME: [&str; 2] = ["libs/azci/src/step_place.rs", "libs/azci/src/step_read.rs"];

static TAKES: &str = "takes names of others";
static WRITES: &str = "writes to a path";

static MODULES: [&str; 4] = ["disk_names", "safe_tar", "step_place", "step_read"];

/// The functions that make something at a path, each with the name that stands before it.
static WAYS: [(&str, &[&str]); 6] = [
    ("DirBuilder", &["new"]),
    ("File", &["create", "create_new", "options"]),
    ("OpenOptions", &["new"]),
    ("fs", &["copy", "create_dir", "create_dir_all", "hard_link", "rename", "symlink", "symlink_dir", "symlink_file", "write"]),
    ("fsio", &["write_private", "write_whole"]),
    ("private", &["append", "create", "create_new", "make_folder", "write"]),
];

fn is(t: &[Located], at: usize, mark: char) -> bool {
    t.get(at).is_some_and(|x| x.tok.is_punct(mark))
}

fn takes(t: &[Located]) -> Vec<usize> {
    let module = |x: &Located| MODULES.iter().any(|name| x.tok.is_ident(name));
    let named = t.iter().enumerate().filter(|(at, x)| module(x) || (x.tok.is_ident("tar") && is(t, at + 1, ':') && is(t, at + 2, ':')));
    named.map(|(_, x)| x.line).chain(strings(t, |text| matches!(text, "ls-files" | "ls-tree" | "read-tree"))).collect()
}

/// The lines with a call of [`WAYS`], and with a `use` that takes such a function out of its module.
fn writes(t: &[Located]) -> Vec<usize> {
    let mut found = Vec::new();
    for at in 0..t.len() {
        let Some((_, functions)) = WAYS.iter().find(|(module, _)| t[at].tok.is_ident(module)) else { continue };
        if !is(t, at + 1, ':') || !is(t, at + 2, ':') {
            continue;
        }
        let first = at + 3;
        let mut depth = 0;
        for k in first..t.len() {
            match &t[k].tok {
                Tok::Punct('{') => depth += 1,
                Tok::Punct('}') => depth -= 1,
                Tok::Ident(name) if (k == first || (depth == 1 && !is(t, k - 1, ':'))) && functions.contains(&name.as_str()) => found.push(t[k].line),
                Tok::Punct(_) | Tok::Ident(_) | Tok::Str(_) => {}
            }
            if depth == 0 {
                break;
            }
        }
    }
    found
}

fn rules() -> Vec<Rule> {
    vec![
        Rule::new(
            TAKES,
            takes,
            &["safe_tar::unpack(&mut stream, folder)", "use crate::step_read::{below, Stands};", "tar::Archive::new(file)", "git(&[\"ls-files\", \"-z\"])"],
            &["let tar = 1;", "names.sort()", "say(\"git ls-files\")"],
        ),
        Rule::new(
            WRITES,
            writes,
            &[
                "std::fs::write(folder.join(name), text)",
                "fs::copy(from, to)?",
                "std::os::unix::fs::symlink(target, at)",
                "let out = fs::File::create(&target)?;",
                "fs::OpenOptions::new().create(true).open(path)",
                "use std::fs::{self, create_dir_all, File};",
                "crate::private::write(&file, text)",
                "use crate::fsio::{read_capped, write_private};",
                "parent.map_or(Ok(()), private::make_folder)",
            ],
            &["fs::read(path)", "fs::File::open(path)", "use std::{fs::{self, File}, io::{copy, Read}};", "io::copy(&mut from, &mut to)", "out.write(bytes)", "fs::symlink_metadata(path)"],
        ),
    ]
}

/// The calls in the files that the gate reads.
fn places() -> Vec<Hit> {
    let base = workspace();
    let read = files(&base, ROOTS, Orphans::Ignore).unwrap_or_else(|wrong| panic!("{}", wrong.join("\n")));
    let (taking, writing): (Vec<Hit>, Vec<Hit>) = hits(&read, &rules()).into_iter().partition(|hit| hit.rule == TAKES);
    for home in HOME {
        assert!(writing.iter().any(|hit| hit.rel == home), "the gate does not see how {home} writes");
    }
    judged(taking, writing, &register())
}

/// The calls of the files that take names of others, by what they use or because the list says so.
fn judged(taking: Vec<Hit>, writing: Vec<Hit>, listed: &Register) -> Vec<Hit> {
    let takes = |file: &str| taking.iter().any(|hit| hit.rel == file) || listed.rows().iter().any(|row| row.file == file);
    writing.into_iter().filter(|hit| !HOME.contains(&hit.rel.as_str()) && takes(&hit.rel)).collect()
}

fn register() -> Register {
    let text = std::fs::read_to_string(workspace().join(PLACES.file)).unwrap_or_else(|e| panic!("{}: {e}", PLACES.file));
    Register::parse(&text).unwrap_or_else(|wrong| panic!("{}: {wrong}", PLACES.file))
}

#[test]
fn a_name_of_somebody_else_is_no_path_of_azci_by_itself() {
    self_test(&rules());
    let silent: Vec<String> = register().rows().iter().filter(|row| row.stays.is_none()).map(|row| row.file.clone()).collect();
    assert!(silent.is_empty(), "{}: no reason behind `|`: {}", PLACES.file, silent.join(", "));
    PLACES.check().unwrap_or_else(|wrong| panic!("\n{wrong}"));
}

/// Writes lower numbers into the list, and takes out the files that have no such call any more. It never writes a higher number.
#[test]
#[cfg_attr(not(feature = "tests-by-hand"), ignore = "it changes foreign_name_places.txt; start it by hand after a call is gone")]
fn write_the_lower_numbers() {
    PLACES.write_the_lower_numbers();
}

#[test]
fn a_file_is_judged_when_it_takes_names_or_stands_in_the_list() {
    let hit = |rule: &str, rel: &str, line| Hit { rel: rel.to_string(), line, rule: rule.to_string(), text: String::new() };
    let listed = Register::parse("1 b.rs | the log of a job\n").unwrap();
    let writing = vec![hit(WRITES, "a.rs", 1), hit(WRITES, "b.rs", 2), hit(WRITES, "b.rs", 3), hit(WRITES, "c.rs", 4), hit(WRITES, HOME[0], 5)];
    let found = judged(vec![hit(TAKES, "a.rs", 9), hit(TAKES, HOME[0], 9)], writing, &listed);
    assert_eq!(found.iter().map(|hit| hit.line).collect::<Vec<_>>(), [1, 2, 3]);
    let told = listed.judge(&found);
    assert_eq!((told.more.len(), told.fewer.len()), (2, 0));
}
