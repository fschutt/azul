use std::fs;

use super::*;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("azcode-compile-{name}-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn item(file: &str, line: usize, level: Level) -> Item {
    Item { file: file.to_string(), line, column: 0, level, text: String::new() }
}

#[test]
fn every_tool_has_a_name_of_its_own_a_program_and_a_marker() {
    let mut names: Vec<&str> = TOOLS.iter().map(|t| t.name()).collect();
    names.sort_unstable();
    let before = names.len();
    names.dedup();
    assert_eq!(names.len(), before);
    for tool in TOOLS {
        assert_eq!(Tool::from_name(tool.name()), Some(tool));
        let (program, args) = tool.argv();
        assert!(!program.is_empty() && !args.is_empty(), "{tool:?}");
        assert!(tool.marker() == "Cargo.toml" || tool.marker() == "go.mod");
    }
    assert_eq!(Tool::CargoCheck.command_line(), "cargo check --message-format=json");
    assert_eq!(Tool::GoVet.command_line(), "go vet ./...");
    assert_eq!(Tool::from_name("  go-test "), Some(Tool::GoTest));
    assert_eq!(Tool::from_name("make"), None);
}

#[test]
fn the_cargo_tools_that_print_json_are_read_as_json() {
    for tool in [Tool::CargoCheck, Tool::CargoBuild, Tool::CargoClippy] {
        assert!(tool.argv().1.contains(&"--message-format=json"), "{tool:?}");
        assert_eq!(tool.reading(), Reading::CargoJson);
    }
    for tool in [Tool::CargoTest, Tool::CargoRun] {
        assert!(!tool.argv().1.contains(&"--message-format=json"), "{tool:?} prints text");
        assert_eq!(tool.reading(), Reading::CargoTestText);
    }
    assert_eq!(Tool::GoBuild.reading(), Reading::GoText);
    assert_eq!(Tool::GoTest.reading(), Reading::GoTest);
    assert_eq!(Tool::CargoFmt.reading(), Reading::Plain);
}

#[test]
fn the_project_is_the_nearest_folder_with_the_marker() {
    let top = temp("root");
    let member = top.join("crates/member/src");
    fs::create_dir_all(&member).unwrap();
    fs::write(top.join("Cargo.toml"), "[workspace]").unwrap();
    fs::write(top.join("crates/member/Cargo.toml"), "[package]").unwrap();
    fs::write(member.join("lib.rs"), "").unwrap();
    assert_eq!(project_root(&member.join("lib.rs"), "Cargo.toml"), Some(top.join("crates/member")));
    assert_eq!(project_root(&top.join("crates"), "Cargo.toml"), Some(top.clone()));
    assert_eq!(project_root(&member, "go.mod"), None, "no go.mod up to the root of the disk");
    assert_eq!(project_root(Path::new("/"), "Cargo.toml"), None);
}

#[test]
fn a_place_is_found_in_the_lines_the_tools_print() {
    let at = |line: &str| locate(line).map(|l| (l.file, l.line, l.column));
    assert_eq!(at("  --> src/main.rs:12:5"), Some(("src/main.rs".to_string(), 12, 5)));
    assert_eq!(at("./main.go:30:2: undefined: foo"), Some(("./main.go".to_string(), 30, 2)));
    assert_eq!(at("main.go:8: declared and not used"), Some(("main.go".to_string(), 8, 0)));
    assert_eq!(at("thread 'x' panicked at src/lib.rs:7:9:"), Some(("src/lib.rs".to_string(), 7, 9)));
    assert_eq!(at("\t/home/me/svc/handler.go:41 +0x1d"), Some(("/home/me/svc/handler.go".to_string(), 41, 0)));
    assert_eq!(at(r"C:\work\a.rs:3:4: error"), Some((r"C:\work\a.rs".to_string(), 3, 4)));
}

#[test]
fn a_line_that_names_no_file_has_no_place() {
    assert_eq!(locate("   Compiling azul v0.0.22"), None);
    assert_eq!(locate("listening on localhost:8080"), None);
    assert_eq!(locate("took 12:30:45 in total"), None);
    assert_eq!(locate("see https://example.com:443/docs"), None);
    assert_eq!(locate("src/main.rs:0:1: line zero"), None);
    assert_eq!(locate(""), None);
}

#[test]
fn the_next_and_the_previous_place_stop_at_the_ends() {
    let mut r = Results::default();
    assert_eq!(r.step(true), Step::Empty);
    assert_eq!(r.first(), Step::Empty);
    for i in 0..3 {
        r.push(item("a.rs", i, Level::Error));
    }
    assert_eq!(r.step(true), Step::At(0), "none current: the first");
    assert_eq!(r.step(true), Step::At(1));
    assert_eq!(r.step(true), Step::At(2));
    assert_eq!(r.step(true), Step::NoMore);
    assert_eq!(r.cursor(), Some(2), "the place stays");
    assert_eq!(r.step(false), Step::At(1));
    assert_eq!(r.first(), Step::At(0));
    assert_eq!(r.step(false), Step::NoMore);
    assert_eq!(r.current().map(|i| i.line), Some(0));
    assert!(r.select(2) && !r.select(3));
    let mut back = Results::default();
    back.push(item("a.rs", 0, Level::Warning));
    back.push(item("a.rs", 1, Level::Error));
    assert_eq!(back.step(false), Step::At(1), "none current, going back: the last");
    assert_eq!((back.errors(), back.warnings()), (1, 1));
}

#[test]
fn a_list_past_its_cap_counts_what_it_leaves_out() {
    let mut r = Results::default();
    for i in 0..MAX_ITEMS + 7 {
        r.push(item("a.rs", i, Level::Info));
    }
    assert_eq!(r.items().len(), MAX_ITEMS);
    assert_eq!(r.dropped(), 7);
}

#[test]
fn lines_are_coloured_by_what_they_say() {
    assert_eq!(classify("error[E0308]: mismatched types"), Class::Error);
    assert_eq!(classify("--- FAIL: TestX (0.00s)"), Class::Error);
    assert_eq!(classify("warning: unused variable: `x`"), Class::Warning);
    assert_eq!(classify("test result: ok. 3 passed"), Class::Good);
    assert_eq!(classify("    Finished dev profile"), Class::Good);
    assert_eq!(classify("   Compiling azul"), Class::Plain);
}

#[test]
fn a_line_is_tidied_and_its_place_is_found() {
    let mut lines = Lines::default();
    lines.push("\u{1b}[1m\u{1b}[31merror\u{1b}[0m: no\tway\u{7}");
    lines.push("  --> src/lib.rs:3:9");
    lines.push(&"x".repeat(MAX_LINE_CHARS + 50));
    assert_eq!(lines.get(0).unwrap().text, "error: no\tway ");
    assert_eq!(lines.get(0).unwrap().class, Class::Error);
    assert_eq!(lines.get(1).unwrap().link, Some(Location { file: "src/lib.rs".to_string(), line: 3, column: 9 }));
    assert_eq!(lines.get(2).unwrap().text.chars().count(), MAX_LINE_CHARS + 1);
    assert!(lines.get(2).unwrap().text.ends_with('\u{2026}'));
}

#[test]
fn the_oldest_lines_go_past_the_cap_and_the_count_says_so() {
    let mut lines = Lines::default();
    for i in 0..MAX_LINES + 5 {
        lines.push(&format!("line {i}"));
    }
    assert_eq!(lines.len(), MAX_LINES);
    assert_eq!(lines.dropped(), 5);
    assert_eq!(lines.get(0).unwrap().text, "line 5");
    assert!(!lines.is_empty());
}

#[test]
fn a_new_run_is_running_and_has_found_nothing() {
    let run = Run::start(Tool::GoBuild, PathBuf::from("/svc"), 7);
    assert!(run.running && run.exit.is_none() && run.lines.is_empty() && run.results.items().is_empty());
    assert_eq!(run.generation, 7);
}

#[test]
fn go_error_lines_are_places_and_everything_else_is_text() {
    let mut reader = Reader::new(Reading::GoText);
    assert_eq!(reader.feed("# example.com/svc", true), vec![Out::Text("# example.com/svc".to_string())]);
    let out = reader.feed("./main.go:30:2: undefined: foo", true);
    assert_eq!(out.len(), 2);
    assert_eq!(out[0], Out::Text("./main.go:30:2: undefined: foo".to_string()));
    assert_eq!(
        out[1],
        Out::Place(Item {
            file: "./main.go".to_string(),
            line: 29,
            column: 1,
            level: Level::Error,
            text: "undefined: foo".to_string()
        })
    );
    // A line that only mentions a place somewhere inside it is text.
    assert_eq!(reader.feed("see main.go:3:4 for more", false).len(), 1);
    let mut plain = Reader::new(Reading::Plain);
    assert_eq!(plain.feed("./main.go:30:2: undefined: foo", true).len(), 1);
    assert!(plain.finish(Some(0)).is_empty());
}

#[test]
fn a_new_run_stops_the_one_before_and_a_late_answer_of_it_is_let_go() {
    let mut state = State::default();
    assert!(!state.running());
    let (first, first_flag) = state.begin(Tool::GoBuild, PathBuf::from("/svc"));
    assert!(state.running());
    assert!(!first_flag.load(Ordering::Relaxed));
    let (second, _flag) = state.begin(Tool::GoVet, PathBuf::from("/svc"));
    assert!(first_flag.load(Ordering::Relaxed), "the first was told to stop");
    assert_eq!(second, first + 1);
    state.take_lines(first, &[("./a.go:1:1: late".to_string(), true)]);
    assert!(state.run.as_ref().unwrap().lines.is_empty(), "a line of the first run is not taken in");
    state.take_lines(second, &[("./a.go:1:1: early".to_string(), true), ("ok".to_string(), false)]);
    let run = state.run.as_ref().unwrap();
    assert_eq!((run.lines.len(), run.results.items().len()), (2, 1));
    state.take_end(second, Some(1), None);
    let run = state.run.as_ref().unwrap();
    assert!(!run.running && run.exit == Some(1));
    assert_eq!(state.last, Some((Tool::GoVet, PathBuf::from("/svc"))));
    assert!(!state.running());
}

#[test]
fn a_program_that_could_not_start_is_said_in_the_output() {
    let mut state = State::default();
    let (generation, _flag) = state.begin(Tool::CargoCheck, PathBuf::from("/x"));
    state.take_end(generation, None, Some("cargo: No such file or directory"));
    let run = state.run.as_ref().unwrap();
    assert_eq!(run.failure.as_deref(), Some("cargo: No such file or directory"));
    assert_eq!(run.lines.get(0).unwrap().text, "cargo: No such file or directory");
}

#[test]
fn the_same_file_is_the_same_path_however_a_tool_wrote_it() {
    let folder = Path::new("/home/me/svc");
    assert_eq!(join_normalized(folder, "./cmd/app/main.go"), PathBuf::from("/home/me/svc/cmd/app/main.go"));
    assert_eq!(join_normalized(folder, "../lib/src/a.rs"), PathBuf::from("/home/me/lib/src/a.rs"));
    assert_eq!(join_normalized(folder, "/abs/b.rs"), PathBuf::from("/abs/b.rs"));
    assert_eq!(join_normalized(folder, "a/../b.rs"), PathBuf::from("/home/me/svc/b.rs"));
    assert_eq!(join_normalized(Path::new("/"), "../../x.rs"), PathBuf::from("/x.rs"));
}

#[test]
fn a_list_made_of_items_starts_at_the_cursor_it_is_given() {
    let items = (0..4).map(|i| item("a.rs", i, Level::Info));
    let mut r = Results::from_items(items, Some(1));
    assert_eq!(r.current().map(|i| i.line), Some(1));
    assert_eq!(r.walk(Walk::Next), Step::At(2));
    assert_eq!(r.walk(Walk::Previous), Step::At(1));
    assert_eq!(r.walk(Walk::First), Step::At(0));
    let off = Results::from_items((0..2).map(|i| item("a.rs", i, Level::Info)), Some(9));
    assert_eq!(off.cursor(), None, "a cursor past the list is none");
}

const RUSTC_ERROR: &str = r#"{"reason":"compiler-message","package_id":"x 0.1.0 (path+file:///w/x)","manifest_path":"/w/x/Cargo.toml","target":{"kind":["lib"],"crate_types":["lib"],"name":"x","src_path":"/w/x/src/lib.rs","edition":"2021"},"message":{"rendered":"error[E0308]: mismatched types\n --> crates/x/src/lib.rs:3:5\n  |\n3 |     \"a\"\n  |     ^^^ expected `u32`, found `&str`\n\n","$message_type":"diagnostic","children":[],"code":{"code":"E0308","explanation":null},"level":"error","message":"mismatched types","spans":[{"byte_end":40,"byte_start":37,"column_end":8,"column_start":5,"expansion":null,"file_name":"crates/x/src/lib.rs","is_primary":true,"label":"expected `u32`, found `&str`","line_end":3,"line_start":3,"suggested_replacement":null,"suggestion_applicability":null,"text":[{"highlight_end":8,"highlight_start":5,"text":"    \"a\""}]}]}}"#;

#[test]
fn a_cargo_error_is_text_and_a_place_with_the_columns_counted_from_zero() {
    let mut reader = Reader::new(Reading::CargoJson);
    let out = reader.feed(RUSTC_ERROR, false);
    let places: Vec<&Item> = out.iter().filter_map(|o| if let Out::Place(i) = o { Some(i) } else { None }).collect();
    assert_eq!(places.len(), 1, "{out:?}");
    assert_eq!(places[0].file, "crates/x/src/lib.rs");
    assert_eq!((places[0].line, places[0].column), (2, 4));
    assert_eq!(places[0].level, Level::Error);
    assert_eq!(places[0].text, "mismatched types");
    assert!(out.iter().any(|o| matches!(o, Out::Text(t) if t.contains("error[E0308]"))), "the rendered message is shown");
}

#[test]
fn a_cargo_line_that_is_not_json_is_text() {
    let mut reader = Reader::new(Reading::CargoJson);
    assert_eq!(reader.feed("    Blocking waiting for file lock on build directory", true), vec![Out::Text("    Blocking waiting for file lock on build directory".to_string())]);
}

#[test]
fn a_place_is_found_on_the_folder_or_above_it() {
    let dir = std::env::temp_dir().join(format!("azcode-resolve-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("crates/x/src")).expect("folders");
    std::fs::write(dir.join("crates/x/src/lib.rs"), "fn a() {}").expect("file");
    let member = dir.join("crates/x");
    assert_eq!(resolve_place(&member, "crates/x/src/lib.rs"), dir.join("crates/x/src/lib.rs"), "cargo prints from the workspace root");
    assert_eq!(resolve_place(&member, "src/lib.rs"), dir.join("crates/x/src/lib.rs"), "or from the member");
    assert_eq!(resolve_place(&member, "src/none.rs"), dir.join("crates/x/src/none.rs"), "a file that is nowhere: the folder's");
    let _cleanup = std::fs::remove_dir_all(&dir);
}
