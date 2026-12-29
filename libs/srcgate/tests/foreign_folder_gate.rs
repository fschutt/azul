//! Gate: one crate looks into folders that somebody else wrote, `libs/foreign-folder`.
//!
//! A folder from the internet or from a shared drive can name programs. `git status` starts the ones in `.git/config` (`filter.x.clean`,
//! `core.fsmonitor`), and the library gix does the same when it opens such a folder. `rustfmt` starts the one in `rust-toolchain.toml`. So a person who
//! only opened the folder in AzDrive or AzCode ran a program of a stranger. `azlin_foreign_folder` reads such folders as data.
//!
//! `foreign_folder_places.txt` beside this file has the places outside of it, each with its number and the reason why it is right:
//!
//! ```text
//! 1 apps/drive/src/command_line.rs | reads what the person typed
//! ```
//!
//! A git repository on a shared drive comes to this computer without its settings and hooks. The sync and the copy of `azul_storage::xfer` see to that, so
//! a call that writes a file of a drive to this disk by itself (`copy_object_guarded`, `download_guarded` and their relatives) is a place too: its reason
//! says why no repository comes that way.
//!
//! What counts: `gix::open`, `gix::discover` and their relatives, and the words `"git"`, `"rustfmt"` and `"gofmt"` as a text, since a program can also be
//! named in a list or a field. Tests are not read. azci has a gate of its own for the word (scripts/ci/git_gate.py), and doc works on our own checkout.

use std::collections::BTreeMap;

use azul_srcgate::{files, hits, self_test, strings, workspace, Hit, Located, Orphans, Root, Rule, Tok};

static PLACES: &str = "libs/srcgate/tests/foreign_folder_places.txt";
static HOME: &str = "libs/foreign-folder/";
static AZCI: &str = "libs/azci/";

static ROOTS: &[Root] = &[
    Root { dir: "apps", min_files: 500 },
    Root { dir: "core", min_files: 20 },
    Root { dir: "dll", min_files: 100 },
    Root { dir: "iso/crates", min_files: 50 },
    Root { dir: "layout", min_files: 50 },
    Root { dir: "libs", min_files: 500 },
];

static OPENS: &str = "opens a repository with gix";
static NAMES: &str = "names a program that obeys the folder";

/// What gix has for opening a repository.
static OPENERS: [&str; 9] =
    ["open", "open_opts", "discover", "discover_opts", "discover_with_environment_overrides", "init", "init_bare", "ThreadSafeRepository", "prepare_clone"];

static BRINGS: &str = "writes a file of a drive to this disk";
/// The crate with these functions, and with the copy that takes only the data of a repository.
static STORAGE: &str = "libs/storage/";

static WRITERS: [&str; 8] = [
    "copy_object_guarded", "copy_object_relayed", "copy_object_when", "copy_object_with_ctl", "download_guarded", "download_to_file", "download_with_ctl",
    "download_with_progress",
];

/// The lines that call one of [`WRITERS`].
fn brings(t: &[Located]) -> Vec<usize> {
    let calls = |at: usize| t.get(at + 1).is_some_and(|x| x.tok.is_punct('(')) && !(at > 0 && t[at - 1].tok.is_ident("fn"));
    let is_writer = |x: &Located| WRITERS.iter().any(|name| x.tok.is_ident(name));
    t.iter().enumerate().filter(|(at, x)| is_writer(x) && calls(*at)).map(|(_, x)| x.line).collect()
}

/// The lines with `gix::open`, also inside of `use gix::{open, ObjectId}`.
fn opens(t: &[Located]) -> Vec<usize> {
    let is = |at: usize, mark: char| t.get(at).is_some_and(|x| x.tok.is_punct(mark));
    let mut found = Vec::new();
    for at in 0..t.len() {
        if !t[at].tok.is_ident("gix") || !is(at + 1, ':') || !is(at + 2, ':') {
            continue;
        }
        let first = at + 3;
        let mut depth = 0;
        // only the first words of the paths: in `gix::{objs::{tree, open}}` the last one is another thing
        for k in first..t.len() {
            match &t[k].tok {
                Tok::Punct('{') => depth += 1,
                Tok::Punct('}') => depth -= 1,
                Tok::Ident(name) if (k == first || (depth == 1 && !is(k - 1, ':'))) && OPENERS.contains(&name.as_str()) => {
                    // `gix::open::Options` is the type of the settings
                    if !(is(k + 1, ':') && is(k + 2, ':') && t.get(k + 3).is_some_and(|x| x.tok.is_ident("Options"))) {
                        found.push(t[k].line);
                    }
                }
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
            OPENS,
            opens,
            &["gix::open(folder)", "gix::discover(folder)?", "gix::open_opts(folder, options)", "use gix::{open, ObjectId};", "gix::ThreadSafeRepository::open(folder)"],
            &["gix::open::Options::isolated()", "std::fs::File::open(path)", "use gix::{objs::{tree, open}, ObjectId};", "gix::hash::ObjectId::null(kind)"],
        ),
        Rule::new(
            NAMES,
            |t| strings(t, |text| matches!(text, "git" | "git.exe" | "rustfmt" | "rustfmt.exe" | "gofmt" | "gofmt.exe" | "cargo-fmt")),
            &["Program::usual(\"git\")", "Command::new(\"rustfmt\")", "Local { program: \"git\" }", "(\"gofmt\", &[\"-l\"])"],
            &["folder.join(\".git\")", "t(\"azcode-git-none\")", "let git = 1;"],
        ),
        Rule::new(
            BRINGS,
            brings,
            &["transfer::download_guarded(drive, key, None, &path, expect)", "copy_object_with_ctl(a, key, None, b, key, ctl)"],
            &["fn download_guarded(drive: &dyn Drive) {}", "xfer::run(&plan, a, b, false, ctl, report)", "use azul_storage::transfer::download_guarded;"],
        ),
    ]
}

/// `1 apps/drive/src/command_line.rs | reads what the person typed`
fn places(text: &str) -> Result<BTreeMap<&str, usize>, String> {
    let mut places = BTreeMap::new();
    for line in text.lines().filter(|line| !line.is_empty() && !line.starts_with('#')) {
        let row = line.split_once(" | ").filter(|(_, reason)| reason.split_whitespace().count() > 1).and_then(|(place, _)| place.split_once(' '));
        let (count, file) = row.ok_or_else(|| format!("no `NUMBER FILE | reason`: {line}"))?;
        let count = count.parse().ok().filter(|count| *count > 0).ok_or_else(|| format!("no number above 0: {line}"))?;
        if places.last_key_value().is_some_and(|(last, _)| *last >= file) {
            return Err(format!("the files stand in the order of the alphabet, each once: {file}"));
        }
        places.insert(file, count);
    }
    Ok(places)
}

/// The files whose number is not the one of the list.
fn wrong(places: &BTreeMap<&str, usize>, hits: &[Hit]) -> Vec<String> {
    let mut found: BTreeMap<&str, Vec<&Hit>> = places.keys().map(|file| (*file, Vec::new())).collect();
    for hit in hits {
        found.entry(&hit.rel).or_default().push(hit);
    }
    let differ = found.into_iter().filter(|(file, hits)| places.get(file).copied().unwrap_or(0) != hits.len());
    differ
        .map(|(file, hits)| {
            let lines: String = hits.iter().map(|hit| format!("\n    line {}: it {}: {}", hit.line, hit.rule, hit.text)).collect();
            format!("{file}: {} places, and the list says {}{lines}", hits.len(), places.get(file).copied().unwrap_or(0))
        })
        .collect()
}

#[test]
fn a_folder_of_somebody_else_is_opened_in_one_crate() {
    self_test(&rules());
    let base = workspace();
    let text = std::fs::read_to_string(base.join(PLACES)).unwrap_or_else(|e| panic!("{PLACES}: {e}"));
    let places = places(&text).unwrap_or_else(|wrong| panic!("{PLACES}: {wrong}"));
    let read = files(&base, ROOTS, Orphans::Ignore).unwrap_or_else(|wrong| panic!("{}", wrong.join("\n")));
    let mut hits = hits(&read, &rules());
    assert!(hits.iter().any(|hit| hit.rel.starts_with(HOME) && hit.rule == OPENS), "the gate does not see how {HOME} opens a repository");
    assert!(hits.iter().any(|hit| hit.rel.starts_with(STORAGE) && hit.rule == BRINGS), "the gate does not see how {STORAGE} writes a file of a drive");
    hits.retain(|hit| !hit.rel.starts_with(HOME) && !(hit.rule == NAMES && hit.rel.starts_with(AZCI)) && !(hit.rule == BRINGS && hit.rel.starts_with(STORAGE)));
    let wrong = wrong(&places, &hits);
    assert!(
        wrong.is_empty(),
        "\n{}\nTake azlin_foreign_folder (libs/foreign-folder/src/lib.rs says how), or write the place and its reason into {PLACES}.",
        wrong.join("\n")
    );
}

#[test]
fn the_list_is_judged_in_both_directions() {
    let hit = |rel: &str, line| Hit { rel: rel.to_string(), line, rule: NAMES.to_string(), text: String::from("Command::new(\"git\")") };
    let list = places("# a comment\n2 a.rs | our own checkout\n1 b.rs | the name of a folder\n").unwrap();
    assert!(wrong(&list, &[hit("a.rs", 1), hit("a.rs", 2), hit("b.rs", 3)]).is_empty());
    assert_eq!(wrong(&list, &[hit("a.rs", 1), hit("a.rs", 2), hit("b.rs", 3), hit("c.rs", 4)]).len(), 1);
    assert_eq!(wrong(&list, &[hit("a.rs", 1), hit("a.rs", 2)]), ["b.rs: 0 places, and the list says 1"]);
    for wrong in ["a.rs", "1 a.rs", "0 a.rs | the name of a folder", "1 a.rs | right", "1 b.rs | a b\n1 a.rs | a b"] {
        assert!(places(wrong).is_err(), "{wrong}");
    }
}
