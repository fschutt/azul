use super::*;

fn root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("doc/ has a parent")
        .to_path_buf()
}

fn owned(list: &[&str]) -> Vec<String> {
    list.iter().map(|n| (*n).to_string()).collect()
}

/// The count of the plain rule for each name, and whether the one-pass function
/// found a reference to it.
fn both(hay: &str, list: &[&str]) -> Vec<(usize, bool)> {
    let found = referenced_names(hay, &owned(list));
    list.iter()
        .zip(found)
        .map(|(name, found)| (reference_count(hay, name), found))
        .collect()
}

/// The text of a few source files followed by api.json, the way `haystack` joins
/// them: a definition, a call in the same file, a longer name that contains a
/// shorter one, comments of every kind, and a call that only api.json spells.
const FIXTURE: &str = "\
pub fn wire_me() {}
pub fn wire_me_too() {}
pub fn alone() {}
pub fn only_in_comments() {}
pub fn from_json() {}
fn caller() {
    wire_me_too();
}
/// call `wire_me` for this and `only_in_comments`
// see wire_me and only_in_comments
 * wire_me in a block comment
#![doc = \"wire_me\"]
let x = prefix_alone_suffix();
    \"fn_body\": \"azul_dll::unified::from_json(x)\",
";

/// The lint that would have caught the map and video bugs must pass now:
/// both are wired, so the tree is clean.
#[test]
fn no_wiring_function_is_orphaned_today() {
    let found = orphaned_wiring_functions(&root());
    assert!(
        found.is_empty(),
        "orphaned widget wiring: {:?}",
        found.iter().map(|o| &o.symbol).collect::<Vec<_>>()
    );
}

/// Prints what the general lint sees. A lint that fires fifty times is a
/// lint everyone learns to skip, so its finding count is part of its
/// contract, not an afterthought.
#[test]
fn the_general_lint_stays_small_enough_to_read() {
    let found = unreferenced_public_fns(&root());
    for o in &found {
        println!("  unreferenced {}:{} {}", o.file, o.line, o.symbol);
    }
    assert!(
        found.is_empty(),
        "{} unreferenced public fn(s) not in doc/orphan_allowlist.txt. Wire them up, delete \
         them, or add them to the allowlist WITH a reason.",
        found.len()
    );
}

/// A doc comment naming the function must NOT count as a reference. That is
/// precisely how `map_widget_dom` looked reachable for months: its own doc
/// said it was the entry point, and no code called it.
#[test]
fn a_doc_mention_is_not_a_call_site() {
    let hay = "/// call `wire_me` for this\n// see wire_me\npub fn wire_me() {}\n";
    assert_eq!(reference_count(hay, "wire_me"), 0);
    let hay2 = "pub fn wire_me() {}\nlet x = wire_me();\n";
    assert_eq!(reference_count(hay2, "wire_me"), 1);
    assert_eq!(referenced_names(hay, &owned(&["wire_me"])), [false]);
    assert_eq!(referenced_names(hay2, &owned(&["wire_me"])), [true]);
}

#[test]
fn the_fixture_has_the_counts_the_rule_gives() {
    let list = [
        "wire_me",
        "wire_me_too",
        "alone",
        "only_in_comments",
        "from_json",
        "azul_dll",
    ];
    let got = both(FIXTURE, &list);
    let counts: Vec<usize> = got.iter().map(|(count, _)| *count).collect();
    assert_eq!(counts, [1, 1, 1, 0, 1, 1], "{got:?}");
    for ((count, found), name) in got.iter().zip(list) {
        assert_eq!(*found, *count > 0, "{name}");
    }
}

#[test]
fn a_name_inside_a_longer_name_is_a_reference() {
    let got = both(FIXTURE, &["wire_me", "alone"]);
    assert_eq!(got, [(1, true), (1, true)]);
}

#[test]
fn a_call_in_the_file_of_the_definition_is_a_reference() {
    let got = both(FIXTURE, &["wire_me_too"]);
    assert_eq!(got, [(1, true)]);
}

#[test]
fn a_call_that_only_api_json_spells_is_a_reference() {
    let got = both(FIXTURE, &["from_json"]);
    assert_eq!(got, [(1, true)]);
}

#[test]
fn a_comment_of_any_kind_is_not_a_reference() {
    let got = both(FIXTURE, &["only_in_comments"]);
    assert_eq!(got, [(0, false)]);
}

#[test]
fn a_line_that_defines_a_longer_name_is_not_a_reference_whatever_else_it_calls() {
    let hay = "pub fn wire_me_more() { wire_me(); }\n";
    assert_eq!(
        both(hay, &["wire_me", "wire_me_more"]),
        [(0, false), (0, false)]
    );
}

#[test]
fn line_ends_and_non_ascii_names_are_read_the_same_way() {
    let hay = "pub fn a_b() {}\r\nlet x = \u{e9}a_b();\r\nlet y = gr\u{f6}\u{df}e_of(1);";
    assert_eq!(
        both(hay, &["a_b", "gr\u{f6}\u{df}e_of", "gr\u{f6}\u{df}e"]),
        [(1, true); 3]
    );
}

#[test]
fn a_repeated_name_and_an_empty_name_answer_like_the_plain_rule() {
    let got = both(FIXTURE, &["alone", "", "alone"]);
    assert_eq!(
        got,
        [(1, true), (reference_count(FIXTURE, ""), true), (1, true)]
    );
    let only_definitions = "pub fn alone() {}\nfn other() {}\n";
    assert_eq!(both(only_definitions, &[""]), [(0, false)]);
    assert!(referenced_names(FIXTURE, &[]).is_empty());
}

/// The same answer as the plain rule for every name a reader could mean: every
/// stretch of name characters of the fixture and every piece of one.
#[test]
fn the_one_pass_answer_is_the_plain_rule_for_every_piece_of_the_fixture() {
    let mut names: BTreeSet<String> = BTreeSet::new();
    for run in FIXTURE
        .split(|c: char| !is_name_char(c))
        .filter(|r| !r.is_empty())
    {
        let chars: Vec<char> = run.chars().collect();
        for from in 0..chars.len() {
            for to in from + 1..=chars.len().min(from + 9) {
                names.insert(chars[from..to].iter().collect());
            }
        }
    }
    let names: Vec<String> = names.into_iter().collect();
    assert!(names.len() > 400, "{} pieces", names.len());
    let found = referenced_names(FIXTURE, &names);
    for (name, found) in names.iter().zip(found) {
        assert_eq!(found, reference_count(FIXTURE, name) > 0, "{name}");
    }
}

#[test]
fn the_lint_reports_the_unreferenced_names_in_file_order_and_skips_the_allowlist() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let write = |path: &str, text: &str| {
        let file = dir.path().join(path);
        std::fs::create_dir_all(file.parent().expect("a parent")).expect("a folder");
        std::fs::write(file, text).expect("a file");
    };
    write(
        "dll/src/unified/a.rs",
        "pub fn used_in_layout() {}\npub fn orphan_one() {}\npub fn allowed_orphan() {}\n\
         #[no_mangle]\npub extern \"C\" fn ffi_surface() {}\n",
    );
    write(
        "dll/src/unified/b.rs",
        "pub const fn orphan_two() {}\npub fn used_in_api() {}\n",
    );
    write("layout/src/c.rs", "fn c() { used_in_layout(); }\n");
    write("api.json", "\"fn_body\": \"used_in_api()\"\n");
    write(
        "doc/orphan_allowlist.txt",
        "# why\nallowed_orphan # kept on purpose\n",
    );
    let found = unreferenced_public_fns(dir.path());
    let got: Vec<(&str, usize, &str)> = found
        .iter()
        .map(|o| (o.file.as_str(), o.line, o.symbol.as_str()))
        .collect();
    let a = "dll/src/unified/a.rs";
    let b = "dll/src/unified/b.rs";
    assert_eq!(got, [(a, 2, "orphan_one"), (b, 1, "orphan_two")]);
    assert!(found[0].why.starts_with("`"), "{}", found[0].why);
}
