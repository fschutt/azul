use super::*;
use crate::{app::Doc, commands::folder_root};

fn state_with(root: &Path, key: &str, text: &str) -> AppState {
    let mut st = AppState::new(RefAny::new(0u8), std::env::temp_dir(), false);
    let grammar = st.grammar();
    st.tabs.open(Doc::open(1, &folder_root(root), key, text.as_bytes(), &grammar));
    st
}

fn put_caret(st: &mut AppState, line: usize, column: usize) {
    let at = Pos::new(line, column);
    if let Some(doc) = st.tabs.active_mut() {
        doc.put_selection(at, at);
    }
}

fn line_of(st: &AppState, n: usize) -> String {
    st.tabs.active().and_then(|d| d.with_text(|t| t.buffer.line(n))).unwrap_or_default()
}

fn caret_at(st: &AppState) -> (usize, usize) {
    let (_, head) = st.tabs.active().expect("a file in front").selection();
    (head.line, head.column)
}

/// A small crate on disk and the index of it, kept in a state whose file in front is its `src/lib.rs`.
fn state_with_index(name: &str) -> (AppState, PathBuf) {
    let dir = std::env::temp_dir().join(format!("azcode-navigate-{name}-{}", std::process::id()));
    let src = dir.join("src");
    std::fs::create_dir_all(&src).expect("the test folder");
    std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n").expect("the manifest");
    let text = "/// Adds two numbers.\npub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n\npub fn twice() -> i32 {\n    add(1, 2) + add(3, 4)\n}\n";
    std::fs::write(src.join("lib.rs"), text).expect("the source");
    let mut st = state_with(&dir, "src/lib.rs", text);
    let options = Options { cache_dir: dir.join("cache"), ..Options::default() };
    let index = Index::open(std::slice::from_ref(&dir), &options, &|_| {});
    let generation = st.code.begin();
    assert!(st.code.take_index(generation, index));
    (st, dir)
}

#[test]
fn a_question_without_an_index_says_why() {
    let _words = crate::l10n::in_english();
    let mut st = state_with(Path::new("/tmp/p"), "a.rs", "fn a() {}\n");
    assert!(index_for(&mut st).is_none());
    assert_eq!(st.notice, "This folder has no code index. Open a folder to get one.");
    let _generation = st.code.begin();
    assert!(index_for(&mut st).is_none());
    assert_eq!(st.notice, "The code index is still being built. Try again in a moment.");
    assert!(symbol_rows(&st, "a").is_empty(), "no index: no symbols");
}

#[test]
fn a_place_is_noted_before_a_jump_leaves_it() {
    let mut st = state_with(Path::new("/tmp/p"), "a.rs", "one\ntwo\nthree\nfour\n");
    put_caret(&mut st, 3, 2);
    note_back(&mut st);
    assert_eq!(st.back.len(), 1);
    assert_eq!(st.back.pop(), Some(BackPlace { path: PathBuf::from("/tmp/p").join("a.rs"), line: 3, column: 2 }));
}

#[test]
fn the_word_before_the_caret_is_completed_from_the_open_files_and_the_key_again_takes_the_next() {
    let mut st = state_with(Path::new("/tmp/p"), "a.rs", "let alpha_one = 1;\nlet alpha_two = 2;\nlet x = al");
    put_caret(&mut st, 2, 10);
    complete_word(&mut st);
    assert_eq!(line_of(&st, 2), "let x = alpha_two", "the nearest line first");
    assert_eq!(caret_at(&st), (2, 17), "the caret stays after the word");
    complete_word(&mut st);
    assert_eq!(line_of(&st, 2), "let x = alpha_one");
    complete_word(&mut st);
    assert_eq!(line_of(&st, 2), "let x = al", "after the last one the word typed is back");
}

#[test]
fn a_completion_that_has_nothing_to_offer_says_so() {
    let _words = crate::l10n::in_english();
    let mut st = state_with(Path::new("/tmp/p"), "a.rs", "zzz");
    put_caret(&mut st, 0, 3);
    complete_word(&mut st);
    assert!(st.notice.contains("zzz"), "{}", st.notice);
    assert_eq!(line_of(&st, 0), "zzz");
    let mut blank = state_with(Path::new("/tmp/p"), "b.rs", "  ");
    put_caret(&mut blank, 0, 2);
    complete_word(&mut blank);
    assert_eq!(blank.notice, "There is no word before the caret to complete.");
}

#[test]
fn hover_says_the_signature_and_the_first_line_of_the_documentation() {
    let (mut st, dir) = state_with_index("hover");
    put_caret(&mut st, 6, 5);
    show_hover(&mut st);
    assert!(st.notice.contains("fn add("), "{}", st.notice);
    assert!(st.notice.contains("Adds two numbers."), "{}", st.notice);
    let _gone = std::fs::remove_dir_all(dir);
}

#[test]
fn the_item_edges_are_the_first_and_the_last_line_of_the_item_the_caret_is_in() {
    let (mut st, dir) = state_with_index("edges");
    put_caret(&mut st, 6, 6);
    item_edge(&mut st, true);
    assert_eq!(caret_at(&st), (5, 0), "the first character of the line of `pub fn twice`");
    put_caret(&mut st, 6, 6);
    item_edge(&mut st, false);
    assert_eq!(caret_at(&st), (7, 1), "after the closing brace");
    let _gone = std::fs::remove_dir_all(dir);
}

#[test]
fn the_symbols_of_the_folder_follow_what_is_typed() {
    let (st, dir) = state_with_index("symbols");
    let rows = symbol_rows(&st, "add");
    assert!(rows.iter().any(|r| r.label.starts_with("add") && r.line == 1), "{rows:#?}");
    assert!(symbol_rows(&st, "twice").iter().all(|r| !r.label.starts_with("add")));
    let _gone = std::fs::remove_dir_all(dir);
}

#[test]
fn a_file_written_is_read_again_by_the_index() {
    let (st, dir) = state_with_index("saved");
    assert!(symbol_rows(&st, "thrice").is_empty());
    let path = dir.join("src").join("lib.rs");
    let mut text = std::fs::read_to_string(&path).expect("the source");
    text.push_str("\npub fn thrice() -> i32 {\n    3\n}\n");
    std::fs::write(&path, text).expect("the source written");
    file_saved(&st, &path);
    assert!(symbol_rows(&st, "thrice").iter().any(|r| r.label.starts_with("thrice")));
    let _gone = std::fs::remove_dir_all(dir);
}

fn project(kind: ProjectKind, dir: &str, name: &str) -> ProjectInfo {
    ProjectInfo { kind, dir: PathBuf::from(dir), name: name.to_string() }
}

#[test]
fn the_package_test_of_a_rust_file_is_the_crate_that_holds_it() {
    let rust = project(ProjectKind::Rust, "/w/crates/demo", "demo");
    let scope = package_scope(&rust, Path::new("/w/crates/demo/src/lib.rs"));
    assert_eq!(scope, Scope::Package("demo".to_string()));
    let command = command_for(CommandKind::Test, ProjectKind::Rust, scope).expect("cargo tests a package");
    assert_eq!(command.args, ["test", "-p", "demo"]);
    let unnamed = project(ProjectKind::Rust, "/w", "");
    assert_eq!(package_scope(&unnamed, Path::new("/w/src/lib.rs")), Scope::Workspace);
}

#[test]
fn the_package_test_of_a_go_file_is_the_folder_of_it() {
    let go = project(ProjectKind::Go, "/w/mod", "example.com/mod");
    let nested = package_scope(&go, Path::new("/w/mod/pkg/util/a_test.go"));
    let command = command_for(CommandKind::Test, ProjectKind::Go, nested).expect("go tests a package");
    assert_eq!(command.args, ["test", "./pkg/util"]);
    let top = package_scope(&go, Path::new("/w/mod/main.go"));
    let command = command_for(CommandKind::Test, ProjectKind::Go, top).expect("go tests a package");
    assert_eq!(command.args, ["test", "."]);
    assert_eq!(package_scope(&go, Path::new("/elsewhere/a.go")), Scope::Workspace, "a file outside the module");
}
